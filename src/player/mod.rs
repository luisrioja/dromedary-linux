//! Queue-based player behind every screen, the media keys and the terminal commands.
//! mpv holds the current file plus the next one, already open, for gapless transitions.

pub mod deck;
pub mod item;
pub mod mpris;
pub mod mpv;
pub mod queue;

use gtk::glib;
use gtk::glib::prelude::*;
use gtk::glib::subclass::prelude::*;
use item::Item;
use mpv::{Device, Event, Mpv, Token};
use queue::{Entry, Queue, Repeat};
use serde::{Deserialize, Serialize};
use std::cell::{Cell, OnceCell, RefCell};
use std::rc::Rc;
use std::time::Duration;

/// What the app forwards to Navidrome (scrobbles) and Audiobookshelf (episode progress).
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Progress {
    Started,
    Scrobble,
    Position(f64),
    Finished,
}

/// The player saved to disk, so a media key or a terminal command can resume after the app was closed.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Session {
    pub items: Vec<Item>,
    pub position: f64,
    pub repeat: Repeat,
}

type ProgressHandler = Box<dyn Fn(&Item, Progress)>;
type UrlResolver = Box<dyn Fn(&Item) -> String>;

mod imp {
    use super::*;
    use gtk::glib::subclass::Signal;
    use std::sync::OnceLock;

    #[derive(Default)]
    pub struct Player {
        pub(super) mpv: OnceCell<Mpv>,
        pub(super) queue: RefCell<Queue>,
        pub(super) playing: Cell<bool>,
        pub(super) buffering: Cell<bool>,
        pub(super) position: Cell<f64>,
        pub(super) duration: Cell<f64>,
        pub(super) rate: Cell<f64>,
        pub(super) volume: Cell<f64>,
        pub(super) devices: RefCell<Vec<Device>>,
        pub(super) device: RefCell<String>,
        /// The load mpv is playing, and the one waiting behind it.
        pub(super) loaded: Cell<Token>,
        pub(super) next: Cell<Option<(Token, u64)>>,
        pub(super) last_token: Cell<Token>,
        /// The current item reached its end (or failed) and nothing has replaced it yet.
        pub(super) ended: Cell<bool>,
        pub(super) failures: Cell<u32>,
        pub(super) scrobbled: Cell<bool>,
        pub(super) last_report: Cell<f64>,
        pub(super) on_progress: RefCell<Option<ProgressHandler>>,
        pub(super) resolver: RefCell<Option<UrlResolver>>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for Player {
        const NAME: &'static str = "DromedaryPlayer";
        type Type = super::Player;
    }

    impl ObjectImpl for Player {
        fn signals() -> &'static [Signal] {
            static SIGNALS: OnceLock<Vec<Signal>> = OnceLock::new();
            SIGNALS.get_or_init(|| {
                vec![
                    // Another item is current (or none).
                    Signal::builder("track").build(),
                    // Playing, buffering, shuffle, repeat, rate, volume or output changed.
                    Signal::builder("state").build(),
                    Signal::builder("queue").build(),
                    // The position moved on by itself.
                    Signal::builder("position").build(),
                    // The position jumped.
                    Signal::builder("seeked").build(),
                    Signal::builder("failed").param_types([String::static_type()]).build(),
                ]
            })
        }
    }
}

glib::wrapper! {
    pub struct Player(ObjectSubclass<imp::Player>);
}

fn random(below: usize) -> usize {
    glib::random_int_range(0, below as i32) as usize
}

impl Player {
    pub fn new(volume: f64, device: &str) -> Self {
        let player: Self = glib::Object::new();
        let imp = player.imp();
        imp.rate.set(1.0);
        imp.volume.set(volume);
        imp.device.replace(device.into());
        let (send, receive) = async_channel::unbounded();
        match Mpv::new(move |event| drop(send.send_blocking(event))) {
            Ok(mpv) => {
                mpv.set_volume(volume);
                mpv.set_device(device);
                let _ = imp.mpv.set(mpv);
            }
            Err(error) => eprintln!("dromedary: mpv: {error}"),
        }
        let weak = player.downgrade();
        glib::spawn_future_local(async move {
            while let Ok(event) = receive.recv().await {
                let Some(player) = weak.upgrade() else { return };
                player.handle(event);
            }
        });
        player
    }

    pub fn set_progress_handler(&self, handler: impl Fn(&Item, Progress) + 'static) {
        self.imp().on_progress.replace(Some(Box::new(handler)));
    }

    /// Lets the app swap remote URLs for downloaded files.
    pub fn set_url_resolver(&self, resolver: impl Fn(&Item) -> String + 'static) {
        self.imp().resolver.replace(Some(Box::new(resolver)));
    }

    // MARK: State

    pub fn current(&self) -> Option<Rc<Item>> {
        self.imp().queue.borrow().current().map(|entry| entry.item.clone())
    }
    pub fn current_uid(&self) -> Option<u64> {
        self.imp().queue.borrow().current().map(|entry| entry.uid)
    }
    /// Whether this Navidrome song is the current item.
    pub fn is_current_song(&self, id: &str) -> bool {
        self.imp().queue.borrow().current().is_some_and(|entry| entry.item.source == item::Source::Song && entry.item.id == id)
    }
    pub fn up_next(&self) -> Vec<Entry> {
        self.imp().queue.borrow().up_next().to_vec()
    }
    /// The queue around the current entry, and its place in it.
    pub fn entries_around(&self, before: usize, after: usize) -> Option<(Vec<Entry>, usize)> {
        self.imp().queue.borrow().around(before, after)
    }
    /// The last item finished and nothing followed it.
    pub fn has_ended(&self) -> bool {
        self.imp().ended.get()
    }
    pub fn is_playing(&self) -> bool {
        self.imp().playing.get()
    }
    pub fn is_buffering(&self) -> bool {
        self.imp().buffering.get()
    }
    pub fn position(&self) -> f64 {
        self.imp().position.get()
    }
    pub fn duration(&self) -> f64 {
        self.imp().duration.get()
    }
    pub fn rate(&self) -> f64 {
        self.imp().rate.get()
    }
    pub fn volume(&self) -> f64 {
        self.imp().volume.get()
    }
    pub fn shuffled(&self) -> bool {
        self.imp().queue.borrow().shuffled()
    }
    pub fn repeat(&self) -> Repeat {
        self.imp().queue.borrow().repeat
    }
    pub fn devices(&self) -> Vec<Device> {
        self.imp().devices.borrow().clone()
    }
    pub fn device(&self) -> String {
        self.imp().device.borrow().clone()
    }

    pub fn session(&self) -> Option<Session> {
        let queue = self.imp().queue.borrow();
        let current = queue.current()?;
        // Enough to carry on for days without writing a whole library to disk at every song.
        let items = std::iter::once(current).chain(queue.up_next()).take(500).map(|entry| (*entry.item).clone()).collect();
        let position = if current.item.is_live() { 0.0 } else { self.position() };
        Some(Session { items, position, repeat: queue.repeat })
    }

    // MARK: Queue control

    pub fn play(&self, items: Vec<Item>, start: usize, shuffled: bool, position: f64) {
        if items.is_empty() {
            return;
        }
        self.imp().queue.borrow_mut().play(items, start, shuffled, &mut random);
        self.imp().failures.set(0);
        self.load_current(position);
        self.emit("queue");
        self.emit("state");
    }

    pub fn play_next(&self, items: Vec<Item>) {
        if self.current().is_none() {
            return self.play(items, 0, false, 0.0);
        }
        self.imp().queue.borrow_mut().play_next(items);
        self.queue_changed();
    }

    pub fn play_later(&self, items: Vec<Item>) {
        if self.current().is_none() {
            return self.play(items, 0, false, 0.0);
        }
        self.imp().queue.borrow_mut().play_later(items);
        self.queue_changed();
    }

    pub fn remove_from_up_next(&self, uid: u64) {
        if self.imp().queue.borrow_mut().remove(uid) {
            self.queue_changed();
        }
    }

    pub fn move_in_up_next(&self, uid: u64, target: u64) {
        if self.imp().queue.borrow_mut().move_to(uid, target) {
            self.queue_changed();
        }
    }

    pub fn jump(&self, uid: u64) {
        if self.imp().queue.borrow_mut().jump(uid) {
            self.load_current(0.0);
            self.emit("queue");
        }
    }

    pub fn toggle_shuffle(&self) {
        self.imp().queue.borrow_mut().toggle_shuffle(&mut random);
        self.queue_changed();
        self.emit("state");
    }

    pub fn cycle_repeat(&self) {
        self.imp().queue.borrow_mut().cycle_repeat();
        self.preload();
        self.emit("state");
    }

    pub fn set_repeat(&self, repeat: Repeat) {
        self.imp().queue.borrow_mut().repeat = repeat;
        self.preload();
        self.emit("state");
    }

    fn queue_changed(&self) {
        self.preload();
        self.emit("queue");
    }

    // MARK: Transport

    pub fn toggle(&self) {
        if self.is_playing() { self.pause() } else { self.resume() }
    }

    pub fn resume(&self) {
        if self.current().is_none() || self.is_playing() {
            return;
        }
        if self.imp().ended.get() {
            // Something may have been added after the queue ran out: go on with it instead of repeating the last song.
            let more = self.imp().failures.get() == 0 && self.imp().queue.borrow().automatic_next().is_some();
            return if more { self.advance() } else { self.load_current(0.0) };
        }
        self.with_mpv(|mpv| mpv.set_paused(false));
        self.set_playing(true);
    }

    pub fn pause(&self) {
        if !self.is_playing() {
            return;
        }
        self.with_mpv(|mpv| mpv.set_paused(true));
        if let Some(item) = self.current().filter(|item| item.is_podcast()) {
            self.report(&item, Progress::Position(self.position()));
        }
        self.set_playing(false);
    }

    /// Empties the queue.
    pub fn stop(&self) {
        self.pause();
        let imp = self.imp();
        imp.queue.borrow_mut().clear();
        imp.loaded.set(0);
        imp.next.set(None);
        self.with_mpv(Mpv::stop);
        self.emit("track");
        self.emit("queue");
    }

    pub fn next(&self) {
        if self.current().is_none() {
            return;
        }
        if self.imp().queue.borrow_mut().next() {
            self.load_current(0.0);
            self.emit("queue");
        } else {
            self.pause();
            self.seek(0.0);
        }
    }

    pub fn previous(&self) {
        let Some(item) = self.current() else { return };
        if self.position() > 3.0 || self.imp().queue.borrow().is_first() || item.is_live() {
            return self.seek(0.0);
        }
        self.imp().queue.borrow_mut().previous();
        self.load_current(0.0);
        self.emit("queue");
    }

    /// Next song, or 30 seconds ahead in a podcast, like the buttons on screen.
    pub fn forward(&self) {
        if self.current().is_some_and(|item| item.is_podcast()) { self.skip(30.0) } else { self.next() }
    }

    /// Previous song, or 15 seconds back in a podcast.
    pub fn backward(&self) {
        if self.current().is_some_and(|item| item.is_podcast()) { self.skip(-15.0) } else { self.previous() }
    }

    pub fn seek(&self, seconds: f64) {
        let Some(item) = self.current().filter(|item| !item.is_live()) else { return };
        let imp = self.imp();
        if imp.ended.get() {
            // mpv has already closed the file.
            if seconds > 0.0 {
                self.load_current(seconds);
            }
        } else {
            self.with_mpv(|mpv| mpv.seek(seconds));
        }
        imp.position.set(seconds);
        if item.is_podcast() {
            imp.last_report.set(seconds);
        }
        self.emit("seeked");
    }

    pub fn skip(&self, seconds: f64) {
        self.seek((self.position() + seconds).clamp(0.0, self.duration().max(0.0)));
    }

    pub fn set_rate(&self, rate: f64) {
        self.imp().rate.set(rate.clamp(0.25, 4.0));
        self.with_mpv(|mpv| mpv.set_speed(self.rate()));
        self.emit("state");
    }

    /// Percent, 0 to 100.
    pub fn set_volume(&self, volume: f64) {
        let volume = volume.clamp(0.0, 100.0);
        if volume != self.volume() {
            self.imp().volume.set(volume);
            self.with_mpv(|mpv| mpv.set_volume(volume));
            self.emit("state");
        }
    }

    pub fn set_device(&self, name: &str) {
        self.imp().device.replace(name.into());
        self.with_mpv(|mpv| mpv.set_device(name));
        self.emit("state");
    }

    /// How often "position" fires: often while a scrubber or lyrics are on screen, rarely otherwise.
    pub fn set_position_step(&self, seconds: f64) {
        self.with_mpv(|mpv| mpv.set_position_step(seconds));
    }

    // MARK: Internals

    fn emit(&self, signal: &str) {
        self.emit_by_name::<()>(signal, &[]);
    }

    fn with_mpv(&self, action: impl FnOnce(&Mpv)) {
        if let Some(mpv) = self.imp().mpv.get() {
            action(mpv);
        }
    }

    fn report(&self, item: &Item, progress: Progress) {
        if let Some(handler) = &*self.imp().on_progress.borrow() {
            handler(item, progress);
        }
    }

    fn set_playing(&self, playing: bool) {
        if self.imp().playing.replace(playing) != playing {
            self.emit("state");
        }
    }

    fn new_token(&self) -> Token {
        let token = self.imp().last_token.get() + 1;
        self.imp().last_token.set(token);
        token
    }

    fn url(&self, item: &Item) -> String {
        self.imp().resolver.borrow().as_ref().map_or_else(|| item.stream_url.clone(), |resolve| resolve(item))
    }

    fn load_current(&self, position: f64) {
        let Some(item) = self.current() else { return };
        let imp = self.imp();
        let token = self.new_token();
        imp.loaded.set(token);
        imp.next.set(None);
        let url = self.url(&item);
        self.with_mpv(|mpv| {
            mpv.load(token, &url, position, false);
            mpv.set_paused(false);
        });
        self.preload();
        self.begin(&item, position);
        self.set_playing(true);
    }

    /// The bookkeeping for a new current item, whoever started it.
    fn begin(&self, item: &Item, position: f64) {
        let imp = self.imp();
        imp.ended.set(false);
        imp.position.set(position);
        imp.duration.set(item.duration.unwrap_or(0.0));
        imp.scrobbled.set(false);
        imp.last_report.set(position);
        self.report(item, Progress::Started);
        self.emit("track");
    }

    fn preload(&self) {
        let imp = self.imp();
        if imp.next.take().is_some() {
            self.with_mpv(Mpv::clear_next);
        }
        let next = {
            let queue = imp.queue.borrow();
            let live = queue.current().is_none_or(|entry| entry.item.is_live());
            queue.automatic_next().filter(|entry| !live && !entry.item.is_live()).cloned()
        };
        if let Some(entry) = next {
            let token = self.new_token();
            imp.next.set(Some((token, entry.uid)));
            let url = self.url(&entry.item);
            self.with_mpv(|mpv| mpv.load(token, &url, 0.0, true));
        }
    }

    fn handle(&self, event: Event) {
        let imp = self.imp();
        match event {
            Event::Started(token) if token == imp.loaded.get() => {}
            Event::Started(token) => match imp.next.get() {
                Some((next, uid)) if next == token => {
                    // mpv moved on by itself, without a gap.
                    imp.next.set(None);
                    imp.loaded.set(token);
                    imp.queue.borrow_mut().jump(uid);
                    if let Some(item) = self.current() {
                        self.preload();
                        self.begin(&item, 0.0);
                        self.emit("queue");
                    }
                }
                // It moved on to an entry the user had just replaced.
                _ if imp.ended.get() => self.advance(),
                _ => {}
            },
            Event::Finished(token) if token == imp.loaded.get() => {
                if let Some(item) = self.current() {
                    self.report(&item, Progress::Finished);
                }
                self.end_reached();
            }
            Event::Failed(token, reason) if token == imp.loaded.get() => {
                let title = self.current().map(|item| item.title.clone()).unwrap_or_default();
                self.emit_by_name::<()>("failed", &[&format!("{title}: {reason}")]);
                imp.failures.set(imp.failures.get() + 1);
                if imp.failures.get() >= 3 {
                    // The server is probably down: don't burn through the whole queue.
                    imp.next.set(None);
                    self.with_mpv(Mpv::stop);
                }
                self.end_reached();
            }
            Event::Finished(_) | Event::Failed(..) => {}
            Event::Position(seconds) => self.tick(seconds),
            Event::Duration(seconds) => {
                // Transcoded streams only carry an estimate, so what the library says wins when they disagree.
                let known = self.current().and_then(|item| item.duration).filter(|&duration| duration > 0.0);
                if seconds > 0.0 && known.is_none_or(|known| (known - seconds).abs() < 3.0) {
                    imp.duration.set(seconds);
                    self.emit("state");
                    self.emit("position");
                }
            }
            Event::Buffering(buffering) => {
                if imp.buffering.replace(buffering) != buffering {
                    self.emit("state");
                }
            }
            Event::Devices(devices) => {
                imp.devices.replace(devices);
                self.emit("state");
            }
        }
    }

    fn end_reached(&self) {
        let imp = self.imp();
        imp.ended.set(true);
        if imp.next.get().is_none() {
            let stopped = imp.failures.get() >= 3 || imp.queue.borrow().automatic_next().is_none();
            if stopped { self.set_playing(false) } else { self.advance() }
            return;
        }
        // mpv normally starts the next file right away. If it was appended a moment too late it won't.
        let token = imp.loaded.get();
        glib::timeout_add_local_once(Duration::from_millis(1500), glib::clone!(
            #[weak(rename_to = player)] self,
            move || {
                let imp = player.imp();
                if imp.ended.get() && imp.loaded.get() == token {
                    player.advance();
                }
            }
        ));
    }

    /// Loads what comes after an item that ended.
    fn advance(&self) {
        let imp = self.imp();
        let next = imp.queue.borrow().automatic_next().map(|entry| entry.uid);
        match next {
            Some(uid) => {
                imp.queue.borrow_mut().jump(uid);
                self.load_current(0.0);
                self.emit("queue");
            }
            None => self.set_playing(false),
        }
    }

    fn tick(&self, seconds: f64) {
        let imp = self.imp();
        let Some(item) = self.current() else { return };
        if imp.ended.get() {
            return;
        }
        imp.failures.set(0);
        imp.position.set(seconds);
        // Subsonic convention: scrobble at 50% or 4 minutes.
        let duration = self.duration();
        if item.source == item::Source::Song && !imp.scrobbled.get() && duration > 0.0 && seconds >= (duration / 2.0).min(240.0) {
            imp.scrobbled.set(true);
            self.report(&item, Progress::Scrobble);
        }
        if item.is_podcast() && (seconds - imp.last_report.get()).abs() >= 15.0 {
            imp.last_report.set(seconds);
            self.report(&item, Progress::Position(seconds));
        }
        self.emit("position");
    }
}
