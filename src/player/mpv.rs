//! Just enough of libmpv's client API to play audio, wrapped so the rest of the app never sees a pointer.
//!
//! Every call from the GTK thread uses mpv's asynchronous functions: opening a slow stream or an audio
//! device can never stall the interface. A dedicated thread waits for events and forwards the useful ones.

use std::collections::HashMap;
use std::ffi::{CStr, CString, c_char, c_int, c_void};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

#[repr(C)]
struct Handle {
    _opaque: [u8; 0],
}

#[repr(C)]
#[derive(Clone, Copy)]
union NodeValue {
    string: *mut c_char,
    flag: c_int,
    int64: i64,
    double: f64,
    list: *mut NodeList,
}

#[repr(C)]
#[derive(Clone, Copy)]
struct Node {
    value: NodeValue,
    format: c_int,
}

#[repr(C)]
struct NodeList {
    num: c_int,
    values: *mut Node,
    keys: *mut *mut c_char,
}

#[repr(C)]
struct RawEvent {
    id: c_int,
    error: c_int,
    userdata: u64,
    data: *mut c_void,
}

#[repr(C)]
struct PropertyEvent {
    name: *const c_char,
    format: c_int,
    data: *mut c_void,
}

#[repr(C)]
struct StartFileEvent {
    entry: i64,
}

#[repr(C)]
struct EndFileEvent {
    reason: c_int,
    error: c_int,
    entry: i64,
}

const FORMAT_STRING: c_int = 1;
const FORMAT_FLAG: c_int = 3;
const FORMAT_INT64: c_int = 4;
const FORMAT_DOUBLE: c_int = 5;
const FORMAT_NODE: c_int = 6;
const FORMAT_ARRAY: c_int = 7;
const FORMAT_MAP: c_int = 8;

const EVENT_SHUTDOWN: c_int = 1;
const EVENT_COMMAND_REPLY: c_int = 5;
const EVENT_START_FILE: c_int = 6;
const EVENT_END_FILE: c_int = 7;
const EVENT_PROPERTY_CHANGE: c_int = 22;

unsafe extern "C" {
    fn mpv_create() -> *mut Handle;
    fn mpv_initialize(handle: *mut Handle) -> c_int;
    fn mpv_terminate_destroy(handle: *mut Handle);
    fn mpv_error_string(error: c_int) -> *const c_char;
    fn mpv_set_option_string(handle: *mut Handle, name: *const c_char, data: *const c_char) -> c_int;
    fn mpv_command_node_async(handle: *mut Handle, userdata: u64, args: *mut Node) -> c_int;
    fn mpv_set_property_async(handle: *mut Handle, userdata: u64, name: *const c_char, format: c_int, data: *mut c_void) -> c_int;
    fn mpv_observe_property(handle: *mut Handle, userdata: u64, name: *const c_char, format: c_int) -> c_int;
    fn mpv_wait_event(handle: *mut Handle, timeout: f64) -> *mut RawEvent;
}

/// Identifies one `load`, so events about a file that was already replaced can be told apart.
pub type Token = u64;

#[derive(Clone, Debug, PartialEq)]
pub enum Event {
    Started(Token),
    /// Played to the end.
    Finished(Token),
    Failed(Token, String),
    Position(f64),
    Duration(f64),
    Buffering(bool),
    Devices(Vec<Device>),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Device {
    pub name: String,
    pub description: String,
}

struct Shared {
    handle: *mut Handle,
    /// Minimum change in position worth waking the interface for, as `f64` bits.
    position_step: AtomicU64,
}

// SAFETY: the mpv client API is documented as thread-safe for every function used here;
// only `mpv_wait_event` is restricted to one thread, and only the event thread calls it.
unsafe impl Send for Shared {}
unsafe impl Sync for Shared {}

pub struct Mpv(Arc<Shared>);

impl Mpv {
    pub fn new(send: impl Fn(Event) + Send + 'static) -> Result<Self, String> {
        // mpv refuses to start unless numbers use a point, and GTK has just applied the user's locale.
        // SAFETY: called from the main thread during startup, with a valid C string.
        unsafe { libc::setlocale(libc::LC_NUMERIC, c"C".as_ptr()) };
        // SAFETY: no preconditions; null is handled below.
        let handle = unsafe { mpv_create() };
        if handle.is_null() {
            return Err("mpv_create".into());
        }
        let shared = Arc::new(Shared { handle, position_step: AtomicU64::new(0.5f64.to_bits()) });
        for (name, value) in OPTIONS {
            set_option(handle, name, value);
        }
        // Stream URLs carry credentials, and mpv doesn't check certificates unless told to.
        let bundles = ["/etc/ssl/certs/ca-certificates.crt", "/etc/pki/tls/certs/ca-bundle.crt", "/etc/ssl/ca-bundle.pem"];
        if let Some(bundle) = bundles.into_iter().find(|path| std::path::Path::new(path).exists()) {
            set_option(handle, "tls-ca-file", bundle);
        }
        if let Some(output) = std::env::var("DROMEDARY_AO").ok().filter(|value| !value.is_empty()) {
            set_option(handle, "ao", &output);
        }
        // SAFETY: the handle is valid and not initialized yet.
        let status = unsafe { mpv_initialize(handle) };
        if status < 0 {
            // SAFETY: nothing else holds the handle.
            unsafe { mpv_terminate_destroy(handle) };
            return Err(error_text(status));
        }
        for (name, format) in [
            (c"time-pos", FORMAT_DOUBLE),
            (c"duration", FORMAT_DOUBLE),
            (c"paused-for-cache", FORMAT_FLAG),
            (c"audio-device-list", FORMAT_NODE),
        ] {
            // SAFETY: valid handle and static strings.
            unsafe { mpv_observe_property(handle, 0, name.as_ptr(), format) };
        }
        let events = shared.clone();
        std::thread::Builder::new()
            .name("dromedary-mpv".into())
            .spawn(move || event_loop(&events, send))
            .map_err(|error| error.to_string())?;
        Ok(Self(shared))
    }

    /// Plays `url` now, or right after what is playing when `append` is set (mpv opens it ahead of time,
    /// which is what makes the transition gapless).
    pub fn load(&self, token: Token, url: &str, start: f64, append: bool) {
        let mode = if append { "append" } else { "replace" };
        let mut arguments = vec![("name", Arg::from("loadfile")), ("url", url.into()), ("flags", mode.into())];
        if start > 0.0 {
            // Named arguments: `options` changed position between mpv releases.
            arguments.push(("options", Arg::Map(vec![("start", format!("{start:.3}").into())])));
        }
        self.command(token, arguments);
    }

    /// Drops whatever was appended, keeping the current file.
    pub fn clear_next(&self) {
        self.command(0, vec![("name", "playlist-clear".into())]);
    }

    pub fn stop(&self) {
        self.command(0, vec![("name", "stop".into())]);
    }

    pub fn seek(&self, seconds: f64) {
        self.command(0, vec![("name", "seek".into()), ("target", format!("{seconds:.3}").into()), ("flags", "absolute+exact".into())]);
    }

    pub fn set_paused(&self, paused: bool) {
        self.set_flag(c"pause", paused);
    }

    pub fn set_speed(&self, speed: f64) {
        self.set_double(c"speed", speed);
    }

    pub fn set_volume(&self, percent: f64) {
        self.set_double(c"volume", percent);
    }

    pub fn set_device(&self, name: &str) {
        let Ok(name) = CString::new(name) else { return };
        let mut pointer = name.as_ptr();
        // SAFETY: mpv copies the string before returning.
        unsafe { mpv_set_property_async(self.0.handle, 0, c"audio-device".as_ptr(), FORMAT_STRING, (&raw mut pointer).cast()) };
    }

    pub fn set_position_step(&self, seconds: f64) {
        self.0.position_step.store(seconds.to_bits(), Ordering::Relaxed);
    }

    fn set_flag(&self, name: &CStr, value: bool) {
        let mut value = c_int::from(value);
        // SAFETY: mpv copies the value before returning.
        unsafe { mpv_set_property_async(self.0.handle, 0, name.as_ptr(), FORMAT_FLAG, (&raw mut value).cast()) };
    }

    fn set_double(&self, name: &CStr, mut value: f64) {
        // SAFETY: mpv copies the value before returning.
        unsafe { mpv_set_property_async(self.0.handle, 0, name.as_ptr(), FORMAT_DOUBLE, (&raw mut value).cast()) };
    }

    fn command(&self, token: Token, arguments: Vec<(&'static str, Arg)>) {
        let mut built = BuiltMap::new(&arguments);
        // SAFETY: `built` outlives the call and mpv copies the whole tree before returning.
        unsafe { mpv_command_node_async(self.0.handle, token, &raw mut built.node) };
    }
}

const OPTIONS: &[(&str, &str)] = &[
    ("vid", "no"),
    ("audio-display", "no"),
    ("terminal", "no"),
    ("idle", "yes"),
    ("ytdl", "no"),
    ("load-scripts", "no"),
    ("sub", "no"),
    ("audio-client-name", "Dromedary"),
    ("user-agent", concat!("Dromedary/", env!("CARGO_PKG_VERSION"))),
    // "weak" is bit-perfect gapless within an album and reopens the device when the format changes.
    ("gapless-audio", "weak"),
    ("prefetch-playlist", "yes"),
    ("cache", "yes"),
    ("demuxer-max-bytes", "64MiB"),
    ("demuxer-max-back-bytes", "32MiB"),
    ("network-timeout", "30"),
    ("tls-verify", "yes"),
    ("volume-max", "100"),
];

fn set_option(handle: *mut Handle, name: &str, value: &str) {
    let (Ok(c_name), Ok(c_value)) = (CString::new(name), CString::new(value)) else { return };
    // SAFETY: valid handle and strings.
    let status = unsafe { mpv_set_option_string(handle, c_name.as_ptr(), c_value.as_ptr()) };
    if status < 0 {
        eprintln!("dromedary: mpv option {name}: {}", error_text(status));
    }
}

fn error_text(error: c_int) -> String {
    // SAFETY: returns a static string for any value.
    unsafe { CStr::from_ptr(mpv_error_string(error)) }.to_string_lossy().into_owned()
}

enum Arg {
    Text(String),
    Map(Vec<(&'static str, Arg)>),
}

impl From<&str> for Arg {
    fn from(text: &str) -> Self {
        Arg::Text(text.into())
    }
}

impl From<String> for Arg {
    fn from(text: String) -> Self {
        Arg::Text(text)
    }
}

/// A `Node` map plus everything it points to. Boxed parts keep their address when the struct moves.
struct BuiltMap {
    node: Node,
    _list: Box<NodeList>,
    _values: Vec<Node>,
    _keys: Vec<*mut c_char>,
    _strings: Vec<CString>,
    _children: Vec<BuiltMap>,
}

impl BuiltMap {
    fn new(entries: &[(&str, Arg)]) -> Self {
        let (mut strings, mut children, mut values, mut keys) = (Vec::new(), Vec::new(), Vec::new(), Vec::new());
        // URLs and numbers never contain NUL; if one ever did, an empty string just fails to load.
        let mut text = |value: &str| -> *mut c_char {
            let string = CString::new(value).unwrap_or_default();
            let pointer = string.as_ptr().cast_mut();
            strings.push(string);
            pointer
        };
        for (key, value) in entries {
            keys.push(text(key));
            values.push(match value {
                Arg::Text(value) => Node { value: NodeValue { string: text(value) }, format: FORMAT_STRING },
                Arg::Map(entries) => {
                    let child = BuiltMap::new(entries);
                    let node = child.node;
                    children.push(child);
                    node
                }
            });
        }
        let mut list = Box::new(NodeList { num: values.len() as c_int, values: values.as_mut_ptr(), keys: keys.as_mut_ptr() });
        let node = Node { value: NodeValue { list: &raw mut *list }, format: FORMAT_MAP };
        Self { node, _list: list, _values: values, _keys: keys, _strings: strings, _children: children }
    }
}

/// Looks a key up in a map node.
///
/// # Safety
/// `node` must come from mpv and still be alive.
unsafe fn lookup(node: &Node, key: &str) -> Option<Node> {
    if node.format != FORMAT_MAP {
        return None;
    }
    // SAFETY: the format says this is a map, whose arrays hold `num` elements.
    unsafe {
        let list = &*node.value.list;
        (0..list.num as usize)
            .find(|&index| CStr::from_ptr(*list.keys.add(index)).to_bytes() == key.as_bytes())
            .map(|index| *list.values.add(index))
    }
}

/// # Safety
/// `node` must come from mpv and still be alive.
unsafe fn devices(node: &Node) -> Vec<Device> {
    if node.format != FORMAT_ARRAY {
        return Vec::new();
    }
    // SAFETY: the format says this is an array of `num` nodes; strings are checked by format.
    unsafe {
        let list = &*node.value.list;
        let text = |node: &Node, key| {
            lookup(node, key)
                .filter(|value| value.format == FORMAT_STRING)
                .map(|value| CStr::from_ptr(value.value.string).to_string_lossy().into_owned())
        };
        (0..list.num as usize)
            .filter_map(|index| {
                let node = &*list.values.add(index);
                Some(Device { name: text(node, "name")?, description: text(node, "description").unwrap_or_default() })
            })
            .collect()
    }
}

fn event_loop(shared: &Shared, send: impl Fn(Event)) {
    // mpv numbers playlist entries; the reply to each load says which number our token got.
    let mut tokens: HashMap<i64, Token> = HashMap::new();
    let mut last_position = f64::NEG_INFINITY;
    loop {
        // SAFETY: only this thread waits for events; the event stays valid until the next call.
        let event = unsafe { &*mpv_wait_event(shared.handle, -1.0) };
        match event.id {
            EVENT_SHUTDOWN => return,
            EVENT_COMMAND_REPLY if event.userdata != 0 => {
                if event.error < 0 {
                    send(Event::Failed(event.userdata, error_text(event.error)));
                } else if !event.data.is_null() {
                    // SAFETY: a successful reply's data is an `mpv_event_command`, whose only field is a node.
                    let entry = unsafe { lookup(&*event.data.cast::<Node>(), "playlist_entry_id") };
                    if let Some(entry) = entry.filter(|entry| entry.format == FORMAT_INT64) {
                        // SAFETY: checked format.
                        tokens.insert(unsafe { entry.value.int64 }, event.userdata);
                    }
                }
            }
            EVENT_START_FILE => {
                // SAFETY: documented payload of this event.
                let entry = unsafe { &*event.data.cast::<StartFileEvent>() }.entry;
                last_position = f64::NEG_INFINITY;
                if let Some(&token) = tokens.get(&entry) {
                    send(Event::Started(token));
                }
            }
            EVENT_END_FILE => {
                // SAFETY: documented payload of this event.
                let end = unsafe { &*event.data.cast::<EndFileEvent>() };
                if let Some(token) = tokens.remove(&end.entry) {
                    match end.reason {
                        0 => send(Event::Finished(token)),
                        4 => send(Event::Failed(token, error_text(end.error))),
                        _ => {}
                    }
                }
                // Entries removed before playing never end; ids only grow, so older ones are gone.
                tokens.retain(|&entry, _| entry > end.entry);
            }
            EVENT_PROPERTY_CHANGE => {
                // SAFETY: documented payload of this event.
                let property = unsafe { &*event.data.cast::<PropertyEvent>() };
                if property.data.is_null() {
                    continue;
                }
                // SAFETY: mpv keeps the name alive with the event.
                let name = unsafe { CStr::from_ptr(property.name) };
                match (name.to_bytes(), property.format) {
                    (b"time-pos", FORMAT_DOUBLE) => {
                        // SAFETY: checked format.
                        let position = unsafe { *property.data.cast::<f64>() };
                        let step = f64::from_bits(shared.position_step.load(Ordering::Relaxed));
                        if (position - last_position).abs() >= step {
                            last_position = position;
                            send(Event::Position(position));
                        }
                    }
                    (b"duration", FORMAT_DOUBLE) => {
                        // SAFETY: checked format.
                        send(Event::Duration(unsafe { *property.data.cast::<f64>() }));
                    }
                    (b"paused-for-cache", FORMAT_FLAG) => {
                        // SAFETY: checked format.
                        send(Event::Buffering(unsafe { *property.data.cast::<c_int>() } != 0));
                    }
                    (b"audio-device-list", FORMAT_NODE) => {
                        // SAFETY: checked format; the node lives as long as the event.
                        send(Event::Devices(unsafe { devices(&*property.data.cast::<Node>()) }));
                    }
                    _ => {}
                }
            }
            _ => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::mpsc::{Receiver, channel};
    use std::time::Duration;

    /// A file that goes away with the test.
    struct Temporary(String);

    impl Drop for Temporary {
        fn drop(&mut self) {
            let _ = std::fs::remove_file(&self.0);
        }
    }

    /// A mono 8 kHz WAV of silence.
    fn wav(name: &str, seconds: f64) -> Temporary {
        let samples = (8000.0 * seconds) as u32;
        let mut data = Vec::new();
        data.extend_from_slice(b"RIFF");
        data.extend_from_slice(&(36 + samples * 2).to_le_bytes());
        data.extend_from_slice(b"WAVEfmt ");
        data.extend_from_slice(&16u32.to_le_bytes());
        for value in [1u16, 1] {
            data.extend_from_slice(&value.to_le_bytes());
        }
        data.extend_from_slice(&8000u32.to_le_bytes());
        data.extend_from_slice(&16000u32.to_le_bytes());
        for value in [2u16, 16] {
            data.extend_from_slice(&value.to_le_bytes());
        }
        data.extend_from_slice(b"data");
        data.extend_from_slice(&(samples * 2).to_le_bytes());
        data.resize(data.len() + samples as usize * 2, 0);
        let path = std::env::temp_dir().join(format!("dromedary-{}-{name}.wav", std::process::id()));
        std::fs::write(&path, data).unwrap();
        Temporary(path.to_string_lossy().into_owned())
    }

    fn player() -> (Mpv, Receiver<Event>) {
        // SAFETY: set before any other thread of this test reads the environment.
        unsafe { std::env::set_var("DROMEDARY_AO", "null") };
        let (send, receive) = channel();
        (Mpv::new(move |event| drop(send.send(event))).unwrap(), receive)
    }

    fn lifecycle(events: &Receiver<Event>, until: &Event) -> Vec<Event> {
        let mut seen = Vec::new();
        while seen.last() != Some(until) {
            let event = events.recv_timeout(Duration::from_secs(10)).expect("event");
            if matches!(event, Event::Started(_) | Event::Finished(_) | Event::Failed(..)) {
                seen.push(event);
            }
        }
        seen
    }

    #[test]
    fn advances_to_the_appended_file_by_itself() {
        let (mpv, events) = player();
        let files = [wav("a", 0.4), wav("b", 0.4)];
        mpv.load(1, &files[0].0, 0.0, false);
        mpv.load(2, &files[1].0, 0.0, true);
        let seen = lifecycle(&events, &Event::Finished(2));
        assert_eq!(seen, [Event::Started(1), Event::Finished(1), Event::Started(2), Event::Finished(2)]);
    }

    #[test]
    fn replacing_is_not_reported_as_finishing_and_starts_where_asked() {
        let (mpv, events) = player();
        let files = [wav("c", 30.0), wav("d", 30.0)];
        mpv.load(1, &files[0].0, 0.0, false);
        lifecycle(&events, &Event::Started(1));
        mpv.load(2, &files[1].0, 29.5, false);
        let seen = lifecycle(&events, &Event::Finished(2));
        assert_eq!(seen, [Event::Started(2), Event::Finished(2)]);
    }

    #[test]
    fn unreadable_files_fail() {
        let (mpv, events) = player();
        mpv.load(7, "/no/existe.flac", 0.0, false);
        let failed = std::iter::from_fn(|| events.recv_timeout(Duration::from_secs(10)).ok()).find(|event| matches!(event, Event::Failed(..)));
        assert!(matches!(failed, Some(Event::Failed(7, _))));
    }
}
