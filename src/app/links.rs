//! The devices connected directly to this one: which are trusted, what they play and the orders they give.
//! The rules are in `docs/devices.md`; the sockets and the encryption, in `link::net`.

use super::{App, app, session, spawn};
use crate::api::subsonic::hex;
use crate::core::config::{Paired, paths, write_atomic};
use crate::core::i18n::{tr, trf};
use crate::link::net::{Conn, Event, Identity, Key, Net, new_key};
use crate::link::wire::{Kind, Message, Queued, State, VERSION, WireItem, code, commitment, show_code, unhex};
use crate::player::item::{Item, Source};
use crate::ui;
use gtk::glib;
use gtk::glib::prelude::*;
use std::cell::{Cell, RefCell};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::net::SocketAddr;
use std::time::Duration;

/// How much of the queue the others get, before and after the current item.
const PREVIOUS: usize = 50;
const NEXT: usize = 500;
const KEEP_ALIVE: Duration = Duration::from_secs(8);

struct Hello {
    id: String,
    name: String,
    run: String,
    paired: bool,
    /// Only controls: see `Kind::Remote`.
    remote: bool,
}

enum Pairing {
    /// This device asked, with this nonce.
    Asked(Vec<u8>),
    /// The other asked: its commitment, and the nonce of this one.
    Answered(Vec<u8>, Vec<u8>),
    /// Both screens show the number. Whether each user has said yes.
    Showing { code: u32, here: bool, there: bool },
}

struct Peer {
    key: Key,
    handshake: Vec<u8>,
    /// The call was from here.
    dialed: Option<String>,
    hello: Option<Hello>,
    pairing: Option<Pairing>,
    /// Trusted by both sides.
    open: bool,
    /// On its way out.
    closing: bool,
    state: State,
    next: Vec<Queued>,
    previous: Vec<WireItem>,
}

impl Peer {
    fn is_remote(&self) -> bool {
        self.hello.as_ref().is_some_and(|hello| hello.remote)
    }
}

struct Found {
    /// Changes each time the device comes back.
    run: String,
    addresses: Vec<SocketAddr>,
    failures: u32,
    /// Two calls at once would end up closing each other.
    calling: bool,
}

/// A device as the interface shows it.
#[derive(Clone, Debug, PartialEq)]
pub struct Shown {
    pub conn: Conn,
    pub id: String,
    pub name: String,
    pub open: bool,
    pub playing: bool,
    /// "Song · Artist", if there's anything loaded.
    pub what: Option<String>,
}

#[derive(Default)]
pub struct Links {
    net: RefCell<Option<Net>>,
    run: RefCell<String>,
    peers: RefCell<BTreeMap<Conn, Peer>>,
    found: RefCell<HashMap<String, Found>>,
    /// Those the user has said no to, until the app closes.
    refused: RefCell<HashSet<Key>>,
    announcing: Cell<bool>,
    queue_changed: Cell<bool>,
    beat: RefCell<Option<glib::SourceId>>,
}

pub fn start(app: &'static App) {
    let links = &app.links;
    for (signal, queue) in [("track", true), ("queue", true), ("state", false), ("seeked", false)] {
        app.player.connect_local(signal, false, move |_| {
            links.announce_soon(queue);
            None
        });
    }
}

fn text(item: &WireItem) -> String {
    if item.subtitle.is_empty() { item.title.clone() } else { format!("{} · {}", item.title, item.subtitle) }
}

/// Made the first time, and only the user can read it.
fn own_key() -> Vec<u8> {
    let file = paths().state.join("device.key");
    if let Some(key) = std::fs::read_to_string(&file).ok().and_then(|text| unhex(text.trim())).filter(|key| key.len() == 32) {
        return key;
    }
    let key = new_key();
    if let Err(error) = write_atomic(&file, hex(&key).as_bytes(), true) {
        eprintln!("dromedary: device key: {error}");
    }
    key
}

fn nonce() -> Vec<u8> {
    new_key()
}

impl Links {
    /// Starts or stops with the setting, and starts again under a new name.
    pub fn restart(&'static self) {
        self.net.take();
        self.peers.take();
        self.found.take();
        app().deck.release();
        if app().devices.is_wanted() {
            let (sender, receiver) = async_channel::unbounded();
            let (id, name) = super::devices::own();
            let run = std::time::UNIX_EPOCH.elapsed().map_or(0, |time| time.as_millis()).to_string();
            self.run.replace(run.clone());
            self.net.replace(Some(Net::start(Identity { key: own_key(), id, name, run }, sender)));
            // For tests: devices to call without looking for them.
            for address in std::env::var("DROMEDARY_LINK_PEERS").unwrap_or_default().split(',').filter_map(|address| address.parse::<SocketAddr>().ok()) {
                self.on_found(address.to_string(), String::new(), vec![address]);
            }
            spawn(async move {
                while let Ok(event) = receiver.recv().await {
                    app().links.handle(event);
                }
            });
        }
        self.changed();
    }

    /// Tells the others before the app closes.
    pub fn leave(&self) {
        self.each(|_| true, |net, conn, _| {
            net.send(conn, Message::Bye);
            net.close(conn);
        });
        // Time for it to go out.
        if !self.peers.take().is_empty() {
            std::thread::sleep(Duration::from_millis(100));
        }
        self.net.take();
    }

    fn changed(&self) {
        app().bus.emit_by_name::<()>("devices", &[]);
    }

    fn send(&self, conn: Conn, message: Message) {
        if let Some(net) = &*self.net.borrow() {
            net.send(conn, message);
        }
    }

    fn each(&self, which: impl Fn(&Peer) -> bool, run: impl Fn(&Net, Conn, &Peer)) {
        if let Some(net) = &*self.net.borrow() {
            self.peers.borrow().iter().filter(|(_, peer)| which(peer)).for_each(|(conn, peer)| run(net, *conn, peer));
        }
    }

    fn is_trusted(&self, key: &Key) -> bool {
        let key = hex(key);
        app().state.borrow().paired.iter().any(|paired| paired.key == key)
    }

    // MARK: What the interface shows

    pub fn shown(&self) -> Vec<Shown> {
        let peers = self.peers.borrow();
        let shown = peers.iter().filter_map(|(conn, peer)| {
            let hello = peer.hello.as_ref().filter(|hello| !peer.closing && !hello.remote)?;
            let what = peer.state.item.as_ref().filter(|_| peer.open).map(text);
            Some(Shown { conn: *conn, id: hello.id.clone(), name: hello.name.clone(), open: peer.open, playing: peer.open && peer.state.playing, what })
        });
        let mut shown: Vec<Shown> = shown.collect();
        shown.sort_by(|a, b| b.playing.cmp(&a.playing).then_with(|| b.open.cmp(&a.open)).then_with(|| a.name.cmp(&b.name)));
        shown
    }

    pub fn paired(&self) -> Vec<Paired> {
        app().state.borrow().paired.clone()
    }

    pub fn forget(&self, key: &str) {
        app().update_state(|state| state.paired.retain(|paired| paired.key != key));
        let gone: Vec<Conn> = self.peers.borrow().iter().filter(|(_, peer)| hex(&peer.key) == key).map(|(conn, _)| *conn).collect();
        gone.into_iter().for_each(|conn| self.hang_up(conn));
        self.changed();
    }

    // MARK: Control

    pub fn control(&'static self, conn: Conn) {
        let peers = self.peers.borrow();
        let Some(peer) = peers.get(&conn).filter(|peer| peer.open) else { return };
        let Some(hello) = &peer.hello else { return };
        let (id, name, state, next, key) = (hello.id.clone(), hello.name.clone(), peer.state.clone(), peer.next.clone(), peer.key);
        drop(peers);
        // By its key: the connection may be replaced by another one with the same device.
        app().deck.control(id, name, state, next, move |message| {
            let links = &app().links;
            let conn = links.peers.borrow().iter().find(|(_, peer)| peer.key == key && peer.open && !peer.closing && !peer.is_remote()).map(|(conn, _)| *conn);
            if let Some(conn) = conn {
                links.send(conn, message);
            }
        });
    }

    fn named(&self, name: Option<&str>) -> Option<Shown> {
        let wanted = name.map(str::to_lowercase);
        let open = self.shown().into_iter().filter(|shown| shown.open);
        let mut found = open.filter(|shown| wanted.as_ref().map_or(shown.what.is_some(), |wanted| shown.name.to_lowercase().contains(wanted)));
        found.next()
    }

    pub fn control_named(&'static self, name: &str) -> bool {
        self.named(Some(name)).map(|shown| self.control(shown.conn)).is_some()
    }

    /// `false` if there's nothing to continue with on a connected device.
    pub fn continue_from(&'static self, name: Option<&str>) -> bool {
        self.named(name).filter(|shown| shown.what.is_some()).map(|shown| self.continue_here(shown.conn)).is_some()
    }

    /// Carries on here with what plays there, and pauses it there. Works with podcasts and radio too.
    pub fn continue_here(&'static self, conn: Conn) {
        let peers = self.peers.borrow();
        let Some(peer) = peers.get(&conn).filter(|peer| peer.open) else { return };
        let Some(item) = peer.state.item.clone() else { return };
        let position = app().deck.target().filter(|(id, _)| peer.hello.as_ref().is_some_and(|hello| hello.id == *id)).map(|_| app().deck.position());
        let position = position.unwrap_or(peer.state.position);
        let after = std::iter::once(item).chain(peer.next.iter().map(|queued| queued.item.clone()));
        let items = peer.previous.iter().cloned().chain(after).map(WireItem::into_item).collect();
        let (start, repeat) = (peer.previous.len(), peer.state.repeat);
        if let Some(hello) = &peer.hello {
            app().devices.continued_from(&hello.id);
        }
        drop(peers);
        app().deck.release();
        self.send(conn, Message::Pause);
        app().player.set_repeat(repeat);
        spawn(session::play_items(items, start, false, position));
    }

    /// Sends there what plays here, and goes on controlling it.
    pub fn send_there(&'static self, conn: Conn) {
        let player = &app().player;
        let Some((entries, start)) = player.entries_around(PREVIOUS, NEXT) else { return };
        let items = entries.iter().map(|entry| WireItem::from(&*entry.item)).collect();
        let position = if entries[start].item.is_live() { 0.0 } else { player.position() };
        self.send(conn, Message::Load { items, start, shuffled: false, position });
        self.send(conn, Message::Repeat { mode: player.repeat() });
        player.pause();
        self.control(conn);
    }

    /// An order from a device that is trusted.
    fn obey(&self, message: Message) {
        let player = &app().player;
        let uid = |entry: &str| entry.parse::<u64>().unwrap_or(0);
        match message {
            Message::Play if player.current().is_none() => session::restore(0),
            Message::Play => player.resume(),
            Message::Pause => player.pause(),
            Message::Next => player.next(),
            Message::Previous => player.previous(),
            Message::Seek { position } if position.is_finite() => player.seek(position.clamp(0.0, player.duration().max(0.0))),
            Message::Rate { value } if value.is_finite() => player.set_rate(value),
            Message::Volume { value } if value.is_finite() => player.set_volume(value),
            Message::Shuffle { on } if on != player.shuffled() => player.toggle_shuffle(),
            Message::Repeat { mode } => player.set_repeat(mode),
            Message::Jump { entry } => player.jump(uid(&entry)),
            Message::Remove { entry } => player.remove_from_up_next(uid(&entry)),
            Message::Move { entry, to } => player.move_in_up_next(uid(&entry), uid(&to)),
            Message::Add { items, next } => {
                let items: Vec<Item> = items.into_iter().filter(|item| item.source == Source::Song).filter_map(|item| session::with_urls(item.into_item())).collect();
                if next { player.play_next(items) } else { player.play_later(items) }
            }
            Message::Load { items, start, shuffled, position } if position.is_finite() => {
                app().deck.release();
                spawn(session::play_items(items.into_iter().map(WireItem::into_item).collect(), start, shuffled, position));
            }
            _ => {}
        }
    }

    // MARK: Telling the others

    fn announce_soon(&'static self, queue: bool) {
        self.queue_changed.set(self.queue_changed.get() || queue);
        if self.peers.borrow().is_empty() || self.announcing.replace(true) {
            return;
        }
        // Several signals come together.
        glib::timeout_add_local_once(Duration::from_millis(60), || {
            let links = &app().links;
            links.announcing.set(false);
            let queue = links.queue_changed.replace(false).then(own_queue);
            let state = own_state();
            links.each(|peer| peer.open, |net, conn, peer| {
                net.send(conn, state.clone());
                if let Some(queue) = queue.as_ref().filter(|_| !peer.is_remote()) {
                    net.send(conn, queue.clone());
                }
            });
        });
    }

    /// Silence would look like sleep.
    fn keep_alive(&'static self) {
        if self.beat.borrow().is_some() {
            return;
        }
        let source = glib::timeout_add_local(KEEP_ALIVE, || {
            let links = &app().links;
            if links.peers.borrow().is_empty() {
                links.beat.take();
                return glib::ControlFlow::Break;
            }
            let state = own_state();
            links.each(|_| true, |net, conn, peer| net.send(conn, if peer.open { state.clone() } else { Message::Ping }));
            glib::ControlFlow::Continue
        });
        self.beat.replace(Some(source));
    }

    // MARK: Connections

    fn handle(&'static self, event: Event) {
        // To find out what happens on somebody's network.
        if std::env::var_os("DROMEDARY_LINK_LOG").is_some() {
            match &event {
                Event::Open { conn, dialed, .. } => eprintln!("link: open {conn}, called {dialed:?}"),
                Event::Received(_, Message::State(_) | Message::Queue { .. } | Message::Ping) => {}
                event => eprintln!("link: {event:?}"),
            }
        }
        match event {
            Event::Found { id, run, addresses } => self.on_found(id, run, addresses),
            Event::Lost { id } => drop(self.found.borrow_mut().remove(&id)),
            Event::Unreachable { id } => self.call_later(id),
            Event::Open { conn, key, handshake, dialed } => {
                let (id, name) = super::devices::own();
                let hello = Message::Hello { version: VERSION, id, name, kind: Kind::Computer, run: self.run.borrow().clone(), paired: self.is_trusted(&key) };
                if let Some(entry) = self.found.borrow_mut().get_mut(dialed.as_deref().unwrap_or_default()) {
                    entry.calling = false;
                }
                self.peers.borrow_mut().insert(conn, Peer { key, handshake, dialed, hello: None, pairing: None, open: false, closing: false, state: State::default(), next: Vec::new(), previous: Vec::new() });
                self.send(conn, hello);
                self.keep_alive();
            }
            Event::Received(conn, message) => self.on_message(conn, message),
            Event::Closed(conn) => self.on_closed(conn),
        }
    }

    fn on_found(&'static self, id: String, run: String, addresses: Vec<SocketAddr>) {
        let again = {
            let mut found = self.found.borrow_mut();
            let entry = found.entry(id.clone()).or_insert(Found { run: String::new(), addresses: Vec::new(), failures: 0, calling: false });
            // It has woken up, or it's reachable in another way: no need to wait for the next call.
            let again = entry.run != run || entry.addresses != addresses;
            if again {
                entry.failures = 0;
            }
            (entry.run, entry.addresses) = (run.clone(), addresses);
            again
        };
        let is_old = |peer: &Peer| peer.hello.as_ref().is_some_and(|hello| hello.id == id && hello.run != run && !run.is_empty());
        let old: Vec<Conn> = self.peers.borrow().iter().filter(|(_, peer)| is_old(peer)).map(|(conn, _)| *conn).collect();
        old.iter().for_each(|conn| self.hang_up(*conn));
        if again {
            self.call(id);
        }
    }

    /// Calls a device that is around, unless it's already connected.
    fn call(&self, id: String) {
        // Someone else could claim the id of a device that is known by its key.
        let known = app().state.borrow().paired.iter().find(|paired| paired.id == id).map(|paired| paired.key.clone());
        let connected = self.peers.borrow().values().any(|peer| {
            let same = peer.dialed.as_ref() == Some(&id) || peer.hello.as_ref().is_some_and(|hello| hello.id == id);
            same && !peer.closing && known.as_ref().is_none_or(|key| *key == hex(&peer.key))
        });
        let mut found = self.found.borrow_mut();
        let (Some(entry), Some(net)) = (found.get_mut(&id), &*self.net.borrow()) else { return };
        if !connected && !entry.calling {
            entry.calling = true;
            net.dial(id, entry.addresses.clone());
        }
    }

    fn call_later(&'static self, id: String) {
        let mut found = self.found.borrow_mut();
        let Some(entry) = found.get_mut(&id) else { return };
        let wait = 5u64.saturating_mul(1 << entry.failures.min(4)).min(60);
        entry.failures += 1;
        entry.calling = false;
        glib::timeout_add_local_once(Duration::from_secs(wait), move || app().links.call(id));
    }

    fn hang_up(&self, conn: Conn) {
        if let Some(peer) = self.peers.borrow_mut().get_mut(&conn) {
            peer.closing = true;
        }
        if let Some(net) = &*self.net.borrow() {
            net.close(conn);
        }
    }

    fn on_closed(&'static self, conn: Conn) {
        let Some(peer) = self.peers.borrow_mut().remove(&conn) else { return };
        if matches!(peer.pairing, Some(Pairing::Showing { .. })) {
            ui::pairing::close();
        }
        let id = peer.hello.as_ref().map(|hello| hello.id.clone());
        let another = self.peers.borrow().values().any(|other| other.key == peer.key && other.is_remote() == peer.is_remote() && !other.closing);
        if let Some(hello) = peer.hello.filter(|hello| !another && app().deck.target().is_some_and(|(id, _)| id == hello.id)) {
            app().deck.release();
            app().toast(&trf("%@ ya no está disponible", &[&hello.name]));
        }
        if !another && let Some(id) = peer.dialed.or(id) {
            if let Some(entry) = self.found.borrow_mut().get_mut(&id) {
                entry.failures = 0;
            }
            self.call_later(id);
        }
        self.changed();
    }

    fn on_message(&'static self, conn: Conn, message: Message) {
        let open = match self.peers.borrow().get(&conn) {
            Some(peer) => peer.open,
            None => return,
        };
        match message {
            Message::Hello { version, id, name, kind, run, paired } if version >= 1 => {
                // It may come from a stranger.
                let name = name.chars().filter(|letter| !letter.is_control()).take(60).collect();
                self.on_hello(conn, Hello { id, name, run, paired, remote: kind == Kind::Remote });
            }
            Message::Bye => self.hang_up(conn),
            Message::PairRequest { .. } | Message::PairNonce { .. } | Message::PairReveal { .. } | Message::PairAccept | Message::PairReject => self.on_pairing(conn, message),
            Message::State(state) if open => {
                let (before, controlled) = {
                    let mut peers = self.peers.borrow_mut();
                    let Some(peer) = peers.get_mut(&conn) else { return };
                    let id = peer.hello.as_ref().map(|hello| hello.id.clone());
                    (std::mem::replace(&mut peer.state, state.clone()), app().deck.target().map(|(id, _)| id) == id)
                };
                let visible = (before.playing, before.item.as_ref().map(|item| &item.id)) != (state.playing, state.item.as_ref().map(|item| &item.id));
                if controlled {
                    app().deck.set_state(state);
                }
                if visible {
                    self.changed();
                }
            }
            Message::Queue { entries, previous } if open => {
                let controlled = {
                    let mut peers = self.peers.borrow_mut();
                    let Some(peer) = peers.get_mut(&conn) else { return };
                    peer.next = entries.clone();
                    peer.previous = previous;
                    app().deck.target().map(|(id, _)| id) == peer.hello.as_ref().map(|hello| hello.id.clone())
                };
                if controlled {
                    app().deck.set_queue(entries);
                }
            }
            message if open => self.obey(message),
            _ => {}
        }
    }

    fn on_hello(&'static self, conn: Conn, hello: Hello) {
        let own = super::devices::own().0;
        if hello.id == own || hello.id.is_empty() {
            return self.hang_up(conn);
        }
        let (key, theirs, run, paired) = {
            let mut peers = self.peers.borrow_mut();
            let Some(peer) = peers.get_mut(&conn) else { return };
            let result = (peer.key, hello.id.clone(), hello.run.clone(), hello.paired);
            peer.hello = Some(hello);
            result
        };
        // Both may have called at once: they have to agree on which connection stays.
        let twin = |(other, peer): (&Conn, &Peer)| {
            let hello = peer.hello.as_ref().filter(|hello| *other != conn && peer.key == key && hello.id == theirs && !peer.closing)?;
            Some((*other, hello.run == run))
        };
        let twin = self.peers.borrow().iter().find_map(twin);
        if let Some((twin, same_run)) = twin {
            let from_here = |conn: Conn| self.peers.borrow().get(&conn).is_some_and(|peer| peer.dialed.is_some());
            let stays = |conn: Conn| from_here(conn) == (own < theirs);
            // One from before it went to sleep is no longer any good.
            if same_run && stays(twin) && !stays(conn) {
                return self.hang_up(conn);
            }
            self.hang_up(twin);
        }
        if paired && self.is_trusted(&key) {
            self.open(conn);
        }
        self.changed();
    }

    fn open(&'static self, conn: Conn) {
        if let Some(peer) = self.peers.borrow_mut().get_mut(&conn) {
            peer.open = true;
            peer.pairing = None;
        }
        self.send(conn, own_state());
        // The lock screen has no use for it.
        if !self.peers.borrow().get(&conn).is_some_and(Peer::is_remote) {
            self.send(conn, own_queue());
        }
        self.changed();
    }

    // MARK: Pairing

    /// The user wants to connect with a device that isn't trusted yet.
    pub fn pair(&self, conn: Conn) {
        let nonce = nonce();
        let commitment = hex(&commitment(&nonce));
        if let Some(peer) = self.peers.borrow_mut().get_mut(&conn) {
            self.refused.borrow_mut().remove(&peer.key);
            peer.pairing = Some(Pairing::Asked(nonce));
        }
        self.send(conn, Message::PairRequest { commitment });
    }

    /// The user's answer to whether both screens show the same number.
    pub fn answer(&'static self, conn: Conn, same: bool) {
        self.send(conn, if same { Message::PairAccept } else { Message::PairReject });
        let both = {
            let mut peers = self.peers.borrow_mut();
            let Some(peer) = peers.get_mut(&conn) else { return };
            if !same {
                self.refused.borrow_mut().insert(peer.key);
                peer.pairing = None;
                false
            } else if let Some(Pairing::Showing { here, there, .. }) = &mut peer.pairing {
                *here = true;
                *there
            } else {
                false
            }
        };
        if both {
            self.trust(conn);
        } else if same {
            app().toast(tr("Ahora acéptalo en el otro dispositivo."));
        }
    }

    fn trust(&'static self, conn: Conn) {
        let paired = self.peers.borrow().get(&conn).and_then(|peer| {
            let hello = peer.hello.as_ref()?;
            Some(Paired { id: hello.id.clone(), name: hello.name.clone(), key: hex(&peer.key) })
        });
        let Some(paired) = paired else { return };
        ui::pairing::close();
        app().toast(&trf("Conectado con %@", &[&paired.name]));
        app().update_state(|state| {
            state.paired.retain(|other| other.key != paired.key && other.id != paired.id);
            state.paired.push(paired);
        });
        self.open(conn);
    }

    fn on_pairing(&'static self, conn: Conn, message: Message) {
        enum Then {
            Nothing,
            Send(Message),
            Show(String, u32),
            Trust,
            Stop,
        }
        let then = {
            let mut peers = self.peers.borrow_mut();
            let Some(peer) = peers.get_mut(&conn) else { return };
            let name = peer.hello.as_ref().map(|hello| hello.name.clone()).unwrap_or_default();
            let first = peer.hello.as_ref().is_some_and(|hello| hello.id < super::devices::own().0);
            match (message, peer.pairing.take()) {
                // If both ask at once, the one with the lower id does.
                (Message::PairRequest { commitment }, asked @ (None | Some(Pairing::Asked(_)))) if !peer.open && (asked.is_none() || first) => {
                    // Strangers can't make the app come up, nor insist.
                    match unhex(&commitment).filter(|_| ui::window::is_on_screen() && !ui::pairing::is_open() && !self.refused.borrow().contains(&peer.key)) {
                        Some(commitment) => {
                            let nonce = nonce();
                            let answer = Message::PairNonce { nonce: hex(&nonce) };
                            peer.pairing = Some(Pairing::Answered(commitment, nonce));
                            Then::Send(answer)
                        }
                        None => Then::Send(Message::PairReject),
                    }
                }
                (Message::PairNonce { nonce }, Some(Pairing::Asked(own))) => match unhex(&nonce) {
                    Some(theirs) => {
                        let code = code(&peer.handshake, &own, &theirs);
                        peer.pairing = Some(Pairing::Showing { code, here: false, there: false });
                        self.send(conn, Message::PairReveal { nonce: hex(&own) });
                        Then::Show(name, code)
                    }
                    None => Then::Stop,
                },
                (Message::PairReveal { nonce }, Some(Pairing::Answered(promised, own))) => match unhex(&nonce).filter(|theirs| commitment(theirs)[..] == promised[..]) {
                    Some(theirs) => {
                        let code = code(&peer.handshake, &theirs, &own);
                        peer.pairing = Some(Pairing::Showing { code, here: false, there: false });
                        Then::Show(name, code)
                    }
                    None => Then::Stop,
                },
                (Message::PairAccept, Some(Pairing::Showing { code, here, .. })) => {
                    peer.pairing = Some(Pairing::Showing { code, here, there: true });
                    if here { Then::Trust } else { Then::Nothing }
                }
                (Message::PairReject, Some(_)) => {
                    ui::pairing::close();
                    app().toast(&trf("%@ no ha aceptado la conexión. Abre Dromedary allí e inténtalo otra vez.", &[&name]));
                    Then::Nothing
                }
                (_, pairing) => {
                    peer.pairing = pairing;
                    Then::Nothing
                }
            }
        };
        match then {
            Then::Nothing => {}
            Then::Send(message) => self.send(conn, message),
            Then::Show(name, code) => ui::pairing::present(conn, &name, &show_code(code)),
            Then::Trust => self.trust(conn),
            Then::Stop => self.hang_up(conn),
        }
    }
}

// MARK: This device

fn own_state() -> Message {
    let player = &app().player;
    let current = player.current();
    Message::State(State {
        entry: player.current_uid().map(|uid| uid.to_string()),
        item: current.as_ref().map(|item| WireItem { starred: app().is_item_starred(item), ..WireItem::from(&**item) }),
        playing: player.is_playing(),
        buffering: player.is_buffering(),
        position: if current.is_some_and(|item| item.is_live()) { 0.0 } else { player.position() },
        duration: player.duration(),
        rate: player.rate(),
        volume: player.volume(),
        shuffle: player.shuffled(),
        repeat: player.repeat(),
    })
}

fn own_queue() -> Message {
    let Some((all, current)) = app().player.entries_around(PREVIOUS, NEXT) else { return Message::Queue { entries: Vec::new(), previous: Vec::new() } };
    let previous = all[..current].iter().map(|entry| WireItem::from(&*entry.item)).collect();
    let entries = all[current + 1..].iter().map(|entry| Queued { entry: entry.uid.to_string(), item: WireItem::from(&*entry.item) }).collect();
    Message::Queue { entries, previous }
}

/// The addresses that an item from another device has in this one.
pub fn dress(item: WireItem) -> Item {
    let mut item = item.into_item();
    item.artwork_url = match (item.source, item.cover_id.as_deref()) {
        (Source::Song, Some(cover)) => app().subsonic().ok().and_then(|client| client.cover_url(cover, 600)),
        (Source::Podcast, Some(podcast)) => app().audiobookshelf().ok().and_then(|client| client.cover_url(podcast)),
        _ => None,
    };
    if item.source == Source::Radio && item.subtitle.is_empty() {
        item.subtitle = tr("Radio").into();
    }
    item
}
