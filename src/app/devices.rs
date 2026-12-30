//! The user's other devices: what plays on them, and carrying on with it here. The rules, shared with the
//! other apps, are in `docs/devices.md`.

use super::{App, app, spawn};
use crate::api::subsonic::{CLIENT_NAME, NowPlaying, PlayQueue, Song, Subsonic};
use crate::core::http::Result;
use crate::core::i18n::{tr, trf};
use crate::core::{RUNTIME, background};
use crate::player::Player;
use crate::player::item::Source;
use crate::ui;
use gtk::prelude::*;
use gtk::{gio, glib};
use std::cell::{Cell, RefCell};
use std::time::Duration;

/// Two devices this many seconds apart are at the same point of a song.
const SAME_POINT: f64 = 5.0;
/// Navidrome keeps paused devices for a long time, but by then they are asleep.
const MINUTES_PAUSED: u32 = 30;
/// How much of the queue is saved around the current song.
const BEFORE: usize = 50;
const AFTER: usize = 500;

#[derive(Clone, Debug, PartialEq)]
pub struct Device {
    /// How it introduced itself to the server.
    client: String,
    pub name: String,
    /// Only Dromedary has one.
    pub id: Option<String>,
    pub playing: bool,
    position: f64,
    pub song: Song,
}

impl Device {
    /// "Song · Artist"
    pub fn what(&self) -> String {
        match self.song.artist.as_deref().filter(|artist| !artist.is_empty()) {
            Some(artist) => format!("{} · {artist}", self.song.title),
            None => self.song.title.clone(),
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
struct Report {
    song: String,
    playing: bool,
    rate: f64,
}

#[derive(Default)]
pub struct Devices {
    /// Whether the server has what this needs; unknown until it answers.
    supported: Cell<Option<bool>>,
    looking: Cell<bool>,
    others: RefCell<Vec<Device>>,
    continued_from: RefCell<Option<String>>,
    /// Lists of devices on screen.
    lists: Cell<u32>,
    reported: RefCell<Option<Report>>,
    /// A song that started before the server said what it supports.
    unannounced: RefCell<Option<String>>,
    /// The position isn't where the last report said it would be.
    jumped: Cell<bool>,
    buffering: Cell<bool>,
    playing: Cell<bool>,
    report: RefCell<Option<glib::SourceId>>,
    save: RefCell<Option<glib::SourceId>>,
    refresh: RefCell<Option<glib::SourceId>>,
}

/// The calls that introduce this device, in the order things happened. Never two at once: the first time, Navidrome
/// would take them for two devices.
pub fn in_order(work: impl Future<Output = Result<()>> + Send + 'static) {
    static ORDER: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());
    RUNTIME.spawn(async move {
        let _turn = ORDER.lock().await;
        work.await
    });
}

/// Runs `work` after a pause in the calls, instead of at every one.
fn postpone(timer: &'static RefCell<Option<glib::SourceId>>, delay: Duration, work: impl FnOnce() + 'static) {
    let source = glib::timeout_add_local_once(delay, move || {
        timer.take();
        work();
    });
    if let Some(previous) = timer.replace(Some(source)) {
        previous.remove();
    }
}

pub fn start(app: &'static App) {
    let devices = &app.devices;
    let watch = |signal: &str, run: fn(&'static Devices)| {
        app.player.connect_local(signal, false, move |_| {
            run(devices);
            None
        });
    };
    watch("track", |devices| {
        devices.report_soon(true);
        devices.save_soon();
    });
    watch("seeked", |devices| devices.report_soon(true));
    watch("queue", Devices::save_soon);
    watch("state", |devices| {
        // While it waited for data, the position stayed behind what the server supposes.
        let buffering = super::app().player.is_buffering();
        devices.report_soon(devices.buffering.replace(buffering) && !buffering);
        // The account's queue may be that of the device that carried on in the meantime.
        let playing = super::app().player.is_playing();
        if !devices.playing.replace(playing) && playing {
            devices.save_soon();
        }
        // The first song may start before the server has been asked.
        if devices.supported.get().is_none() { devices.look() } else { devices.schedule() }
    });
    app.bus.connect_local("servers", false, move |_| {
        devices.supported.set(None);
        devices.look();
        None
    });
}

impl Devices {
    fn is_on(&self) -> bool {
        !app().demo && app().config.borrow().share_with_devices && self.supported.get() != Some(false)
    }

    /// The user hasn't turned it off. What goes from device to device doesn't depend on the server's version.
    pub fn is_wanted(&self) -> bool {
        !app().demo && app().config.borrow().share_with_devices
    }

    /// Music that was playing on `id` goes on here.
    pub fn continued_from(&self, id: &str) {
        self.continued_from.replace(Some(id.into()));
    }

    /// Navidrome's client, if it can be used for this.
    fn server(&self) -> Option<Subsonic> {
        app().subsonic().ok().filter(|_| self.is_on() && self.supported.get() == Some(true))
    }

    /// Whether to offer the setting at all: `false` when the server is too old.
    pub fn is_supported(&self) -> bool {
        self.supported.get() != Some(false)
    }

    /// How the calls about playback introduce themselves.
    pub fn client_name(&self) -> String {
        if self.server().is_none() {
            return CLIENT_NAME.into();
        }
        client_name(&own_name(), &own_id())
    }

    pub fn others(&self) -> Vec<Device> {
        self.others.borrow().clone()
    }

    /// After a setting changes. With the feature off, the others stop seeing this device at once.
    pub fn settings_changed(&'static self) {
        if !self.is_on() {
            self.others.take();
            app().bus.emit_by_name::<()>("devices", &[]);
        }
        self.reported.take();
        self.report_soon(true);
        self.save_soon();
        self.look();
        app().links.restart();
    }

    /// Call before turning the feature off or changing the name: what the others see is under the old one.
    pub fn retire(&self) {
        if let Some(goodbye) = self.goodbye() {
            RUNTIME.spawn(goodbye);
        }
    }

    /// The last thing the app does, so that it doesn't seem to go on playing.
    pub fn leave(&self) {
        if let Some(goodbye) = self.goodbye() {
            let _ = RUNTIME.block_on(async { tokio::time::timeout(Duration::from_millis(1500), goodbye).await });
        }
    }

    fn goodbye(&self) -> Option<impl Future<Output = ()> + Send + 'static> {
        let server = self.server()?;
        let last = self.reported.take()?;
        let name = self.client_name();
        Some(async move { drop(server.report_playback(&name, &last.song, "stopped", 0.0, 1.0).await) })
    }

    // MARK: Saying what plays here

    /// The classic "now playing" when a song starts, which Navidrome passes on to services such as Last.fm.
    pub fn announce(&self, song: &str) {
        let Ok(server) = app().subsonic() else { return };
        // Under another name it would look like one more device.
        if self.is_on() && self.supported.get().is_none() {
            self.unannounced.replace(Some(song.into()));
            return;
        }
        let (name, song) = (self.client_name(), song.to_owned());
        in_order(async move { server.scrobble(&name, &song, false).await });
    }

    fn report_soon(&'static self, jumped: bool) {
        self.jumped.set(self.jumped.get() || jumped);
        if self.is_on() {
            postpone(&self.report, Duration::from_millis(500), || app().devices.report());
        }
    }

    fn report(&self) {
        let Some(server) = self.server() else { return };
        let player = &app().player;
        let current = player.current().filter(|item| item.source == Source::Song && !player.has_ended());
        let now = current.map(|item| Report { song: item.id.clone(), playing: player.is_playing(), rate: player.rate() });
        let last = self.reported.replace(now.clone());
        if !self.jumped.take() && now == last {
            return;
        }
        let (song, state) = match (now, last) {
            (Some(now), _) => (now.song, if now.playing { "playing" } else { "paused" }),
            (None, Some(last)) => (last.song, "stopped"),
            (None, None) => return,
        };
        let (name, position, rate) = (self.client_name(), player.position(), player.rate());
        in_order(async move { server.report_playback(&name, &song, state, position, rate).await });
    }

    fn save_soon(&'static self) {
        if self.is_on() {
            postpone(&self.save, Duration::from_secs(2), || app().devices.save());
        }
    }

    fn save(&self) {
        let (Some(server), player) = (self.server(), &app().player) else { return };
        // The account has one queue: once paused, it belongs to whoever carries on.
        if !player.is_playing() {
            return;
        }
        let Some((songs, current)) = player.songs_around(BEFORE, AFTER) else { return };
        let (name, position) = (self.client_name(), player.position());
        in_order(async move { server.save_play_queue(&name, &songs, current, position).await });
    }

    // MARK: Seeing the others

    /// While a list of devices is on screen they are looked at more often.
    pub fn list_shown(&'static self, shown: bool) {
        self.lists.set(if shown { self.lists.get() + 1 } else { self.lists.get().saturating_sub(1) });
        if shown { self.look() } else { self.schedule() }
    }

    fn interval(&self) -> Option<Duration> {
        let player = &app().player;
        let plays_song = player.is_playing() && player.current().is_some_and(|item| item.source == Source::Song);
        let metered = gio::NetworkMonitor::default().is_network_metered();
        let seconds = if !self.is_on() || app().subsonic().is_err() {
            return None;
        } else if self.lists.get() > 0 {
            4
        } else if ui::window::is_on_screen() {
            if metered { 15 } else { 6 }
        } else if plays_song {
            if metered { 60 } else { 10 }
        } else {
            return None;
        };
        Some(Duration::from_secs(seconds))
    }

    fn schedule(&'static self) {
        match self.interval() {
            Some(delay) => postpone(&self.refresh, delay, || app().devices.look()),
            None => drop(self.refresh.take().map(glib::SourceId::remove)),
        }
    }

    /// Looks now, and again later for as long as it makes sense.
    pub fn look(&'static self) {
        if self.interval().is_none() || self.looking.replace(true) {
            return self.schedule();
        }
        spawn(async {
            app().devices.update().await;
            app().devices.looking.set(false);
            app().devices.schedule();
        });
    }

    async fn update(&self) {
        let Ok(server) = app().subsonic() else { return };
        if self.supported.get().is_none() {
            let server = server.clone();
            let Ok(supported) = background(async move { server.supports_devices().await }).await else { return };
            self.supported.set(Some(supported));
            if let Some(song) = self.unannounced.take() {
                self.announce(&song);
            }
            self.report();
            self.save();
        }
        if !self.is_on() {
            return;
        }
        let user = server.username().to_owned();
        // A server that doesn't answer has no devices to offer.
        let entries = background(async move { server.now_playing().await }).await.unwrap_or_default();
        self.found(others(entries, &user, &own_id()));
    }

    fn found(&self, others: Vec<Device>) {
        let player = &app().player;
        let from = self.continued_from.borrow().clone();
        if let Some(from) = &from
            && !others.iter().any(|device| device.playing && device.id.as_ref() == Some(from))
        {
            self.continued_from.take();
        }
        if player.is_playing()
            && let Some(item) = player.current().filter(|item| item.source == Source::Song)
            && let Some(device) = taken_over_by(&item.id, player.position(), from.as_deref(), &others)
        {
            player.pause();
            app().toast(&trf("Ahora suena en %@", &[&device.name]));
        }
        let changed = {
            let before = self.others.borrow();
            let shown = |device: &Device| (device.client.clone(), device.playing, device.song.id.clone());
            !before.iter().map(shown).eq(others.iter().map(shown))
        };
        self.others.replace(others);
        if changed {
            app().bus.emit_by_name::<()>("devices", &[]);
        }
    }

    // MARK: Continue here

    pub async fn continue_here(&'static self, device: Device) {
        let Some(server) = self.server() else { return };
        let mut device = device;
        let mut found = None;
        // Its queue may be about to be saved. Without it, that of another device may do, or else only the song goes on.
        for wait in [0, 2500] {
            if wait > 0 {
                glib::timeout_future(Duration::from_millis(wait)).await;
            }
            let (server, user) = (server.clone(), server.username().to_owned());
            let (entries, queue) = background(async move { tokio::join!(server.now_playing(), server.play_queue()) }).await;
            // The position is only good fresh.
            let fresh = others(entries.unwrap_or_default(), &user, &own_id()).into_iter().find(|other| other.client == device.client);
            device = fresh.unwrap_or(device);
            let queue = queue.unwrap_or_default();
            let is_fresh = queue.changed_by == device.client && queue.songs.get(queue.current_index).is_some_and(|song| song.id == device.song.id);
            found = to_continue(&device, queue);
            if is_fresh || device.id.is_none() || !device.playing {
                break;
            }
        }
        let (songs, start) = found.unwrap_or_else(|| (vec![device.song.clone()], 0));
        self.continued_from.replace(device.id.clone());
        app().play_from(&songs, start, device.position);
        if device.playing {
            let text = if device.id.is_some() { "%@ se pausará en unos segundos" } else { "Sigue sonando en %@" };
            app().toast(&trf(text, &[&device.name]));
        }
        self.look();
    }

    /// By name or part of it; otherwise, the one that plays or the first there is.
    pub async fn continue_from(&'static self, name: Option<String>) {
        // The command may have just started the app.
        self.update().await;
        let others = self.others();
        let wanted = name.map(|name| name.to_lowercase());
        let found = match &wanted {
            Some(name) => others.iter().find(|device| device.name.to_lowercase().contains(name)),
            None => others.iter().find(|device| device.playing).or(others.first()),
        };
        match found.cloned() {
            Some(device) => self.continue_here(device).await,
            None => app().toast(tr("No suena nada en tus otros dispositivos")),
        }
    }
}

// MARK: This device

/// What the settings show when the user hasn't chosen a name.
pub fn default_name() -> String {
    let pretty = std::fs::read_to_string("/etc/machine-info").ok().and_then(|text| {
        let line = text.lines().find_map(|line| line.strip_prefix("PRETTY_HOSTNAME="))?;
        Some(line.trim().trim_matches(['"', '\'']).to_owned())
    });
    pretty.filter(|name| !name.is_empty()).unwrap_or_else(|| glib::host_name().to_string())
}

fn own_name() -> String {
    let chosen = app().config.borrow().device_name.clone();
    if chosen.trim().is_empty() { default_name() } else { chosen }
}

/// Id and name.
pub fn own() -> (String, String) {
    (own_id(), own_name())
}

fn own_id() -> String {
    let id = app().state.borrow().device_id.clone();
    if is_id(&id) {
        return id;
    }
    let id = glib::uuid_string_random()[..6].to_owned();
    app().update_state(|state| state.device_id = id.clone());
    id
}

// MARK: Rules

fn is_id(text: &str) -> bool {
    text.len() == 6 && text.bytes().all(|byte| matches!(byte, b'0'..=b'9' | b'a'..=b'f'))
}

fn client_name(name: &str, id: &str) -> String {
    let name: String = name.chars().map(|letter| if letter.is_control() { ' ' } else { letter }).collect();
    let name: String = name.trim().chars().take(40).collect();
    format!("{CLIENT_NAME}: {} #{id}", name.trim_end())
}

/// The name to show and, if it's a Dromedary, its id.
fn parse_client(client: &str) -> (&str, Option<&str>) {
    let parts = client.strip_prefix(CLIENT_NAME).and_then(|rest| rest.strip_prefix(": ")).and_then(|rest| rest.rsplit_once(" #"));
    match parts {
        Some((name, id)) if is_id(id) && !name.trim().is_empty() => (name, Some(id)),
        _ => (client, None),
    }
}

fn others(entries: Vec<NowPlaying>, user: &str, own_id: &str) -> Vec<Device> {
    let mut devices: Vec<Device> = Vec::new();
    for entry in entries {
        let (name, id) = parse_client(&entry.player_name);
        // After an update the server takes a device for a new one, and the old entry lasts for a while.
        let repeated = devices.iter().any(|device| device.client == entry.player_name);
        let playing = matches!(entry.state.as_str(), "playing" | "starting");
        let asleep = !playing && entry.minutes_ago > MINUTES_PAUSED;
        if !entry.username.eq_ignore_ascii_case(user) || id == Some(own_id) || repeated || asleep {
            continue;
        }
        let (name, id) = (name.to_owned(), id.map(str::to_owned));
        devices.push(Device { client: entry.player_name, name, id, playing, position: entry.position_ms / 1000.0, song: entry.song });
    }
    devices.sort_by(|a, b| b.playing.cmp(&a.playing).then_with(|| a.name.cmp(&b.name)));
    devices
}

/// The device that carried on with what plays here, if any did.
fn taken_over_by<'a>(song: &str, position: f64, continued_from: Option<&str>, others: &'a [Device]) -> Option<&'a Device> {
    others.iter().find(|device| {
        device.playing
            && device.id.is_some()
            && device.id.as_deref() != continued_from
            && device.song.id == song
            && (device.position - position).abs() <= SAME_POINT
    })
}

/// The queue of a device and where it is in it.
fn to_continue(device: &Device, queue: PlayQueue) -> Option<(Vec<Song>, usize)> {
    let is_current = |song: &Song| song.id == device.song.id;
    // Saved a little after the song changes, so it can be behind.
    let from = queue.current_index.min(queue.songs.len());
    let ahead = queue.songs[from..].iter().position(is_current).map(|index| from + index);
    let index = ahead.or_else(|| queue.songs.iter().position(is_current))?;
    Some((queue.songs, index))
}

impl Player {
    /// The songs around the current one, and its place among them.
    fn songs_around(&self, before: usize, after: usize) -> Option<(Vec<String>, usize)> {
        let (entries, current) = self.entries_around(before, after)?;
        let songs = |entries: &[crate::player::queue::Entry]| {
            entries.iter().filter(|entry| entry.item.source == Source::Song).map(|entry| entry.item.id.clone()).collect::<Vec<_>>()
        };
        if entries[current].item.source != Source::Song {
            return None;
        }
        Some((songs(&entries), songs(&entries[..current]).len()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde::Deserialize;

    /// The cases every Dromedary app has to agree on.
    #[derive(Deserialize)]
    struct Cases {
        names: Vec<Name>,
        others: Vec<Others>,
        takeover: Vec<Takeover>,
        r#continue: Vec<Continue>,
    }
    #[derive(Deserialize)]
    struct Name {
        client: String,
        name: String,
        id: Option<String>,
    }
    #[derive(Deserialize)]
    struct Others {
        why: String,
        username: String,
        id: String,
        entries: Vec<NowPlaying>,
        shows: Vec<(String, bool)>,
    }
    #[derive(Deserialize)]
    #[serde(rename_all = "camelCase")]
    struct Takeover {
        why: String,
        song: String,
        position: f64,
        continued_from: Option<String>,
        others: Vec<Other>,
        pause_for: Option<String>,
    }
    #[derive(Deserialize)]
    struct Other {
        id: Option<String>,
        song: String,
        position: f64,
        playing: bool,
    }
    #[derive(Deserialize)]
    struct Continue {
        why: String,
        client: String,
        song: String,
        queue: Queue,
        plays: Vec<String>,
        start: usize,
    }
    #[derive(Deserialize)]
    #[serde(rename_all = "camelCase")]
    struct Queue {
        changed_by: String,
        current_index: usize,
        songs: Vec<String>,
    }

    fn cases() -> Cases {
        serde_json::from_str(include_str!("../../tests/fixtures/devices.json")).unwrap()
    }

    fn song(id: &str) -> Song {
        Song { id: id.into(), ..Song::default() }
    }

    fn device(client: &str, id: Option<String>, on: &str, position: f64, playing: bool) -> Device {
        Device { client: client.into(), name: String::new(), id, playing, position, song: song(on) }
    }

    #[test]
    fn reads_the_names_of_devices() {
        for case in cases().names {
            assert_eq!(parse_client(&case.client), (case.name.as_str(), case.id.as_deref()));
        }
    }

    #[test]
    fn names_itself_so_that_the_others_understand() {
        assert_eq!(client_name("Salón", "00ff00"), "Dromedary: Salón #00ff00");
        assert_eq!(client_name("  a\nb ", "00ff00"), "Dromedary: a b #00ff00");
        let long = client_name(&"ñ".repeat(60), "00ff00");
        assert_eq!(parse_client(&long), ("ñ".repeat(40).as_str(), Some("00ff00")));
    }

    #[test]
    fn pauses_only_when_its_music_went_on_elsewhere() {
        for case in cases().takeover {
            let others: Vec<Device> = case.others.into_iter().map(|other| device("", other.id, &other.song, other.position, other.playing)).collect();
            let found = taken_over_by(&case.song, case.position, case.continued_from.as_deref(), &others);
            assert_eq!(found.and_then(|device| device.id.clone()), case.pause_for, "{}", case.why);
        }
    }

    #[test]
    fn continues_with_the_queue_of_the_device() {
        for case in cases().r#continue {
            let queue = PlayQueue { current_index: case.queue.current_index, changed_by: case.queue.changed_by, songs: case.queue.songs.iter().map(|id| song(id)).collect() };
            let device = device(&case.client, None, &case.song, 0.0, true);
            let (songs, start) = to_continue(&device, queue).unwrap_or_else(|| (vec![device.song.clone()], 0));
            assert_eq!((songs.into_iter().map(|song| song.id).collect::<Vec<_>>(), start), (case.plays, case.start), "{}", case.why);
        }
    }

    #[test]
    fn lists_the_other_devices_of_the_account() {
        for case in cases().others {
            let found = others(case.entries, &case.username, &case.id);
            assert_eq!(found.into_iter().map(|device| (device.name, device.playing)).collect::<Vec<_>>(), case.shows, "{}", case.why);
        }
    }

    #[test]
    fn reads_what_navidrome_answers() {
        let json = r#"{"id":"s","title":"T","artist":"A","duration":75,"username":"u","minutesAgo":0,"playerId":1,
            "playerName":"Dromedary: iPhone #a1b2c3","state":"playing","positionMs":10009,"playbackRate":1}"#;
        let entry: NowPlaying = serde_json::from_str(json).unwrap();
        assert_eq!((entry.song.title.as_str(), entry.position_ms, entry.song.duration), ("T", 10009.0, Some(75)));
        let queue: PlayQueue = serde_json::from_str(r#"{"username":"u","changed":"0001-01-01T00:00:00Z","changedBy":""}"#).unwrap();
        assert_eq!(queue, PlayQueue::default());
    }
}
