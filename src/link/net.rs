//! Sockets, mDNS and encryption. Runs on the background runtime and only tells what happens: every decision is taken
//! by whoever reads the events.

use super::wire::{Message, VERSION};
use crate::core::RUNTIME;
use mdns_sd::{ServiceDaemon, ServiceEvent, ServiceInfo};
use snow::{Builder, TransportState};
use std::collections::HashMap;
use std::io::{Error, ErrorKind, Result};
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::mpsc::{UnboundedReceiver, UnboundedSender, unbounded_channel};
use tokio::task::AbortHandle;
use tokio::time::timeout;

const NOISE: &str = "Noise_XX_25519_ChaChaPoly_SHA256";
const PROLOGUE: &[u8] = b"dromedary/1";
const SERVICE: &str = "_dromedary._tcp.local.";
/// Worth being always the same, for those who want to let it through a firewall.
pub const PORT: u16 = 47533;
const PIECE: usize = 16 * 1024;
const LARGEST: usize = 1024 * 1024;
/// A device that says nothing for this long has gone to sleep.
const SILENCE: Duration = Duration::from_secs(25);
const PATIENCE: Duration = Duration::from_secs(8);
/// Strangers can open connections too.
const MOST_CONNECTIONS: usize = 32;

pub type Conn = u64;
pub type Key = [u8; 32];

#[derive(Clone, Debug)]
pub enum Event {
    /// A device announces itself on the network.
    /// `run` changes each time it starts to listen.
    Found { id: String, run: String, addresses: Vec<SocketAddr> },
    Lost { id: String },
    /// An encrypted connection with whoever holds `key`. `dialed` is the id it was called by, if it was from here.
    Open { conn: Conn, key: Key, handshake: Vec<u8>, dialed: Option<String> },
    Received(Conn, Message),
    Closed(Conn),
    /// Nobody answered the call.
    Unreachable { id: String },
}

pub struct Identity {
    pub key: Vec<u8>,
    pub id: String,
    pub name: String,
    /// Different each time.
    pub run: String,
}

pub fn new_key() -> Vec<u8> {
    builder().generate_keypair().expect("a source of randomness").private
}

pub(super) fn builder<'a>() -> Builder<'a> {
    Builder::new(NOISE.parse().expect("a supported protocol")).prologue(PROLOGUE).expect("set once")
}

struct Shared {
    key: Vec<u8>,
    events: async_channel::Sender<Event>,
    connections: Mutex<HashMap<Conn, UnboundedSender<Message>>>,
    last: Mutex<Conn>,
    tasks: Mutex<Vec<AbortHandle>>,
}

/// Everything stops when it's dropped.
pub struct Net {
    shared: Arc<Shared>,
    mdns: Option<ServiceDaemon>,
    #[cfg(test)]
    port: Option<u16>,
}

impl Net {
    pub fn start(identity: Identity, events: async_channel::Sender<Event>) -> Net {
        // Tests and networks without multicast: "DROMEDARY_LINK=port" listens there and leaves mDNS alone.
        Self::start_on(identity, events, std::env::var("DROMEDARY_LINK").ok().and_then(|port| port.parse().ok()))
    }

    pub(super) fn start_on(identity: Identity, events: async_channel::Sender<Event>, fixed: Option<u16>) -> Net {
        let shared = Arc::new(Shared {
            key: identity.key.clone(),
            events,
            connections: Mutex::default(),
            last: Mutex::default(),
            tasks: Mutex::default(),
        });
        let listener = RUNTIME.block_on(listen(fixed.unwrap_or(PORT)));
        let port = listener.as_ref().and_then(|listener| listener.local_addr().ok()).map(|address| address.port());
        if let Some(listener) = listener {
            let accept = shared.clone();
            shared.spawn(async move {
                loop {
                    match listener.accept().await {
                        Ok((stream, _)) => accept.clone().connected(stream, None),
                        Err(_) => tokio::time::sleep(Duration::from_secs(1)).await,
                    }
                }
            });
        }
        let mdns = port.filter(|_| fixed.is_none()).and_then(|port| match announce(&identity, port) {
            Ok(daemon) => Some(daemon),
            Err(error) => {
                eprintln!("dromedary: mdns: {error}");
                None
            }
        });
        if let Some(found) = mdns.as_ref().and_then(|daemon| daemon.browse(SERVICE).ok()) {
            let browse = shared.clone();
            shared.spawn(async move { browse.browse(found, identity.id).await });
        }
        Net {
            shared,
            mdns,
            #[cfg(test)]
            port,
        }
    }

    #[cfg(test)]
    pub(super) fn port(&self) -> Option<u16> {
        self.port
    }

    pub fn dial(&self, id: String, addresses: Vec<SocketAddr>) {
        let shared = self.shared.clone();
        self.shared.spawn(async move {
            for address in addresses {
                if let Ok(Ok(stream)) = timeout(Duration::from_secs(4), TcpStream::connect(address)).await {
                    return shared.connected(stream, Some(id));
                }
            }
            let _ = shared.events.send(Event::Unreachable { id }).await;
        });
    }

    pub fn send(&self, conn: Conn, message: Message) {
        if let Some(connection) = self.shared.connections.lock().unwrap().get(&conn) {
            let _ = connection.send(message);
        }
    }

    /// What has been sent before still goes out.
    pub fn close(&self, conn: Conn) {
        self.shared.connections.lock().unwrap().remove(&conn);
    }
}

impl Drop for Net {
    fn drop(&mut self) {
        self.shared.tasks.lock().unwrap().drain(..).for_each(|task| task.abort());
        self.shared.connections.lock().unwrap().clear();
        if let Some(mdns) = self.mdns.take() {
            // Says goodbye to the network on its own thread.
            let _ = mdns.shutdown();
        }
    }
}

async fn listen(port: u16) -> Option<TcpListener> {
    for (address, port) in [
        (IpAddr::V6(Ipv6Addr::UNSPECIFIED), port), (IpAddr::V4(Ipv4Addr::UNSPECIFIED), port),
        (IpAddr::V6(Ipv6Addr::UNSPECIFIED), 0), (IpAddr::V4(Ipv4Addr::UNSPECIFIED), 0),
    ] {
        if let Ok(listener) = TcpListener::bind((address, port)).await {
            return Some(listener);
        }
    }
    None
}

fn announce(Identity { id, name, run, .. }: &Identity, port: u16) -> mdns_sd::Result<ServiceDaemon> {
    let daemon = ServiceDaemon::new()?;
    // The label can't be longer than 63 bytes.
    let mut label = name.clone();
    while label.len() > 50 {
        label.pop();
    }
    let properties = [("v", VERSION.to_string()), ("run", run.clone()), ("id", id.clone()), ("name", name.clone()), ("kind", "computer".to_owned())];
    let service = ServiceInfo::new(SERVICE, &format!("{label} {id}"), &format!("dromedary-{id}.local."), "", port, &properties[..])?.enable_addr_auto();
    daemon.register(service)?;
    Ok(daemon)
}

/// A call can reach the same device by several ways: those that work more often go first.
fn sorted(mut addresses: Vec<SocketAddr>) -> Vec<SocketAddr> {
    addresses.sort_by_key(|address| match address.ip() {
        IpAddr::V4(ip) => (ip.is_link_local(), 0),
        IpAddr::V6(_) => (true, 1),
    });
    addresses
}

impl Shared {
    fn spawn(&self, work: impl Future<Output = ()> + Send + 'static) {
        let mut tasks = self.tasks.lock().unwrap();
        tasks.retain(|task| !task.is_finished());
        tasks.push(RUNTIME.spawn(work).abort_handle());
    }

    async fn browse(&self, found: mdns_sd::Receiver<ServiceEvent>, own_id: String) {
        let mut names = HashMap::new();
        while let Ok(event) = found.recv_async().await {
            let event = match event {
                ServiceEvent::ServiceResolved(service) => {
                    let property = |key: &str| service.get_property_val_str(key).unwrap_or_default().to_owned();
                    let id = property("id");
                    // Some only want to be called by one device.
                    let wanted = property("for");
                    if id.is_empty() || id == own_id || property("v").parse::<u32>().is_err() || (!wanted.is_empty() && wanted != own_id) {
                        continue;
                    }
                    names.insert(service.fullname.clone(), id.clone());
                    let addresses = service.get_addresses().iter().map(|ip| match ip {
                        mdns_sd::ScopedIp::V6(v6) => SocketAddr::V6(std::net::SocketAddrV6::new(*v6.addr(), service.port, 0, v6.scope_id().index)),
                        ip => SocketAddr::new(ip.to_ip_addr(), service.port),
                    });
                    // Another machine's loopback would be this one.
                    let addresses = sorted(addresses.filter(|address| !address.ip().is_loopback()).collect());
                    if addresses.is_empty() {
                        continue;
                    }
                    Event::Found { id, run: property("run"), addresses }
                }
                ServiceEvent::ServiceRemoved(_, name) => match names.remove(&name) {
                    Some(id) => Event::Lost { id },
                    None => continue,
                },
                _ => continue,
            };
            if self.events.send(event).await.is_err() {
                return;
            }
        }
    }

    fn connected(self: Arc<Self>, stream: TcpStream, dialed: Option<String>) {
        let this = self.clone();
        self.spawn(async move {
            let _ = stream.set_nodelay(true);
            if this.connections.lock().unwrap().len() >= MOST_CONNECTIONS {
                return;
            }
            match timeout(PATIENCE, this.handshake(stream, dialed.is_some())).await {
                Ok(Ok((stream, noise, key, handshake))) => this.talk(stream, noise, key, handshake, dialed).await,
                _ => {
                    if let Some(id) = dialed {
                        let _ = this.events.send(Event::Unreachable { id }).await;
                    }
                }
            }
        });
    }

    async fn handshake(&self, mut stream: TcpStream, calling: bool) -> Result<(TcpStream, TransportState, Key, Vec<u8>)> {
        let builder = builder().local_private_key(&self.key).map_err(noise_error)?;
        let mut noise = if calling { builder.build_initiator() } else { builder.build_responder() }.map_err(noise_error)?;
        let (mut out, mut payload) = ([0; 256], [0; 256]);
        while !noise.is_handshake_finished() {
            if noise.is_my_turn() {
                let length = noise.write_message(&[], &mut out).map_err(noise_error)?;
                write_frame(&mut stream, &out[..length]).await?;
            } else {
                let frame = read_frame(&mut stream).await?;
                noise.read_message(&frame, &mut payload).map_err(noise_error)?;
            }
        }
        let hash = noise.get_handshake_hash().to_vec();
        let key = noise.get_remote_static().and_then(|key| key.try_into().ok()).ok_or(ErrorKind::InvalidData)?;
        Ok((stream, noise.into_transport_mode().map_err(noise_error)?, key, hash))
    }

    async fn talk(self: Arc<Self>, stream: TcpStream, noise: TransportState, key: Key, handshake: Vec<u8>, dialed: Option<String>) {
        let (sender, outgoing) = unbounded_channel();
        let conn = {
            let mut last = self.last.lock().unwrap();
            *last += 1;
            *last
        };
        self.connections.lock().unwrap().insert(conn, sender);
        let _ = self.events.send(Event::Open { conn, key, handshake, dialed }).await;
        let (read, write) = stream.into_split();
        let noise = Mutex::new(noise);
        // Whichever ends first ends the connection.
        tokio::select! {
            _ = self.listen_to(conn, read, &noise) => {}
            _ = speak(write, outgoing, &noise) => {}
        }
        self.connections.lock().unwrap().remove(&conn);
        let _ = self.events.send(Event::Closed(conn)).await;
    }

    async fn listen_to(&self, conn: Conn, mut stream: impl AsyncReadExt + Unpin, noise: &Mutex<TransportState>) -> Result<()> {
        let mut message = Vec::new();
        let mut piece = vec![0; PIECE + 64];
        loop {
            let frame = timeout(SILENCE, read_frame(&mut stream)).await.map_err(|_| ErrorKind::TimedOut)??;
            if frame.len() > piece.len() {
                return Err(ErrorKind::InvalidData.into());
            }
            let length = noise.lock().unwrap().read_message(&frame, &mut piece).map_err(noise_error)?;
            let Some((last, content)) = piece[..length].split_first() else { continue };
            message.extend_from_slice(content);
            if message.len() > LARGEST {
                return Err(ErrorKind::InvalidData.into());
            }
            if *last == 1 {
                // What can't be understood comes from another version: it isn't worth hanging up.
                if let Ok(message) = serde_json::from_slice(&message) {
                    let _ = self.events.send(Event::Received(conn, message)).await;
                }
                message.clear();
            }
        }
    }
}

async fn speak(mut stream: impl AsyncWriteExt + Unpin, mut outgoing: UnboundedReceiver<Message>, noise: &Mutex<TransportState>) -> Result<()> {
    let mut frame = vec![0; PIECE + 64];
    while let Some(message) = outgoing.recv().await {
        let json = serde_json::to_vec(&message)?;
        let pieces = json.chunks(PIECE);
        let count = pieces.len();
        for (index, piece) in pieces.enumerate() {
            let content = [&[u8::from(index + 1 == count)], piece].concat();
            let length = noise.lock().unwrap().write_message(&content, &mut frame).map_err(noise_error)?;
            timeout(PATIENCE, write_frame(&mut stream, &frame[..length])).await.map_err(|_| ErrorKind::TimedOut)??;
        }
    }
    let _ = stream.shutdown().await;
    Ok(())
}

async fn read_frame(stream: &mut (impl AsyncReadExt + Unpin)) -> Result<Vec<u8>> {
    let mut frame = vec![0; stream.read_u16().await?.into()];
    stream.read_exact(&mut frame).await?;
    Ok(frame)
}

async fn write_frame(stream: &mut (impl AsyncWriteExt + Unpin), content: &[u8]) -> Result<()> {
    let mut frame = Vec::with_capacity(content.len() + 2);
    frame.extend_from_slice(&u16::try_from(content.len()).map_err(|_| ErrorKind::InvalidInput)?.to_be_bytes());
    frame.extend_from_slice(content);
    stream.write_all(&frame).await
}

fn noise_error(error: snow::Error) -> Error {
    Error::other(error.to_string())
}
