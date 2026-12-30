//! What the interface, the media keys and the terminal see and control: the player of this computer or, while the
//! user chooses so, the one of another device. It has the methods and signals of `Player`.

use super::item::Item;
use super::queue::{Entry, Repeat};
use super::{Player, mpv};
use crate::link::wire::{Message, Queued, State, WireItem};
use gtk::glib;
use gtk::glib::prelude::*;
use gtk::glib::subclass::prelude::*;
use std::cell::{Cell, OnceCell, RefCell};
use std::collections::HashMap;
use std::rc::Rc;
use std::time::{Duration, Instant};

/// As many songs as are worth sending of a long list.
const MOST_ITEMS: usize = 500;

type Send = Rc<dyn Fn(Message)>;

/// The player of another device, as far as this one knows.
struct Remote {
    id: String,
    name: String,
    send: Send,
    state: State,
    measured: Instant,
    current: Option<Entry>,
    next: Vec<Entry>,
    /// Names of the entries for their owner. The interface wants numbers.
    names: HashMap<String, u64>,
    last_uid: u64,
}

impl Remote {
    fn uid(&mut self, name: &str) -> u64 {
        if let Some(uid) = self.names.get(name) {
            return *uid;
        }
        self.last_uid += 1;
        self.names.insert(name.into(), self.last_uid);
        self.last_uid
    }

    fn name_of(&self, uid: u64) -> Option<String> {
        self.names.iter().find(|(_, known)| **known == uid).map(|(name, _)| name.clone())
    }

    fn position(&self) -> f64 {
        let moved = if self.state.playing && !self.state.buffering { self.measured.elapsed().as_secs_f64() * self.state.rate } else { 0.0 };
        let position = self.state.position + moved;
        if self.state.duration > 0.0 { position.min(self.state.duration) } else { position }
    }

    /// Before changing something that the position depends on.
    fn settle(&mut self) {
        self.state.position = self.position();
        self.measured = Instant::now();
    }
}

mod imp {
    use super::*;
    use gtk::glib::subclass::Signal;
    use std::sync::OnceLock;

    #[derive(Default)]
    pub struct Deck {
        pub(super) player: OnceCell<Player>,
        pub(super) remote: RefCell<Option<Remote>>,
        /// Gives an item from another device the addresses of its cover in this one.
        pub(super) dress: OnceCell<Box<dyn Fn(WireItem) -> Item>>,
        pub(super) step: Cell<f64>,
        pub(super) ticks: RefCell<Option<glib::SourceId>>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for Deck {
        const NAME: &'static str = "DromedaryDeck";
        type Type = super::Deck;
    }

    impl ObjectImpl for Deck {
        fn signals() -> &'static [Signal] {
            static SIGNALS: OnceLock<Vec<Signal>> = OnceLock::new();
            // Those of `Player`, and "target" when what is controlled changes.
            SIGNALS.get_or_init(|| ["track", "state", "queue", "position", "seeked", "target"].map(|name| Signal::builder(name).build()).into())
        }
    }
}

glib::wrapper! {
    pub struct Deck(ObjectSubclass<imp::Deck>);
}

impl Deck {
    pub fn new(player: &Player, dress: impl Fn(WireItem) -> Item + 'static) -> Self {
        let deck: Self = glib::Object::new();
        let _ = deck.imp().player.set(player.clone());
        let _ = deck.imp().dress.set(Box::new(dress));
        deck.imp().step.set(1.0);
        for signal in ["track", "state", "queue", "position", "seeked"] {
            player.connect_local(signal, false, glib::clone!(#[weak] deck, #[upgrade_or] None, move |_| {
                if !deck.is_remote() {
                    deck.emit(signal);
                }
                None
            }));
        }
        deck
    }

    fn emit(&self, signal: &str) {
        self.emit_by_name::<()>(signal, &[]);
    }

    fn player(&self) -> &Player {
        self.imp().player.get().expect("set in new")
    }

    // MARK: Whose player it is

    pub fn is_remote(&self) -> bool {
        self.imp().remote.borrow().is_some()
    }

    /// Id and name of the device under control, if it's another.
    pub fn target(&self) -> Option<(String, String)> {
        self.imp().remote.borrow().as_ref().map(|remote| (remote.id.clone(), remote.name.clone()))
    }

    pub fn control(&self, id: String, name: String, state: State, next: Vec<Queued>, send: impl Fn(Message) + 'static) {
        self.imp().remote.replace(Some(Remote {
            id,
            name,
            send: Rc::new(send),
            state: State::default(),
            measured: Instant::now(),
            current: None,
            next: Vec::new(),
            names: HashMap::new(),
            last_uid: 0,
        }));
        self.set_queue(next);
        self.set_state(state);
        self.all_changed();
    }

    /// Back to the player of this computer.
    pub fn release(&self) {
        if self.imp().remote.take().is_some() {
            self.all_changed();
        }
    }

    fn all_changed(&self) {
        for signal in ["target", "track", "queue", "state", "seeked"] {
            self.emit(signal);
        }
        self.tick();
    }

    /// The other device tells how it is.
    pub fn set_state(&self, state: State) {
        let changed = {
            let mut remote = self.imp().remote.borrow_mut();
            let Some(remote) = remote.as_mut() else { return };
            let before = remote.current.as_ref().map(|entry| entry.uid);
            let uid = state.entry.clone().map(|name| remote.uid(&name));
            remote.current = match (uid, state.item.clone(), remote.current.take()) {
                // The same entry keeps its item, so that covers don't load again.
                (Some(uid), Some(_), Some(entry)) if entry.uid == uid => Some(entry),
                (Some(uid), Some(item), _) => Some(Entry { uid, item: Rc::new(self.dress(item)) }),
                _ => None,
            };
            remote.state = state;
            remote.measured = Instant::now();
            before != remote.current.as_ref().map(|entry| entry.uid)
        };
        if changed {
            self.emit("track");
        }
        self.emit("state");
        self.emit("seeked");
        self.tick();
    }

    pub fn set_queue(&self, next: Vec<Queued>) {
        {
            let mut remote = self.imp().remote.borrow_mut();
            let Some(remote) = remote.as_mut() else { return };
            remote.next = next.into_iter().map(|queued| Entry { uid: remote.uid(&queued.entry), item: Rc::new(self.dress(queued.item)) }).collect();
        }
        self.emit("queue");
    }

    fn dress(&self, item: WireItem) -> Item {
        self.imp().dress.get().expect("set in new")(item)
    }

    /// "position" for a remote player: this computer has to count the time.
    fn tick(&self) {
        if let Some(ticks) = self.imp().ticks.take() {
            ticks.remove();
        }
        if self.is_remote() && self.is_playing() {
            let every = Duration::from_secs_f64(self.imp().step.get().max(0.1));
            let source = glib::timeout_add_local(every, glib::clone!(#[weak(rename_to = deck)] self, #[upgrade_or] glib::ControlFlow::Break, move || {
                deck.emit("position");
                glib::ControlFlow::Continue
            }));
            self.imp().ticks.replace(Some(source));
        }
    }

    fn remote<T>(&self, read: impl FnOnce(&Remote) -> T) -> Option<T> {
        self.imp().remote.borrow().as_ref().map(read)
    }

    /// Sends an order, if it's another device's player. `expect` anticipates the result, which its state will confirm.
    fn order(&self, message: Message, expect: impl FnOnce(&mut Remote)) -> bool {
        let send = {
            let mut remote = self.imp().remote.borrow_mut();
            let Some(remote) = remote.as_mut() else { return false };
            remote.settle();
            expect(remote);
            remote.send.clone()
        };
        send(message);
        self.emit("state");
        self.tick();
        true
    }

    fn order_about(&self, uid: u64, message: impl FnOnce(String) -> Message) -> bool {
        match self.remote(|remote| remote.name_of(uid)) {
            Some(Some(entry)) => self.order(message(entry), |_| {}),
            Some(None) => true,
            None => false,
        }
    }

    // MARK: State

    pub fn current(&self) -> Option<Rc<Item>> {
        self.remote(|remote| remote.current.as_ref().map(|entry| entry.item.clone())).unwrap_or_else(|| self.player().current())
    }
    pub fn current_uid(&self) -> Option<u64> {
        self.remote(|remote| remote.current.as_ref().map(|entry| entry.uid)).unwrap_or_else(|| self.player().current_uid())
    }
    pub fn is_current_song(&self, id: &str) -> bool {
        self.current().is_some_and(|item| item.source == super::item::Source::Song && item.id == id)
    }
    pub fn up_next(&self) -> Vec<Entry> {
        self.remote(|remote| remote.next.clone()).unwrap_or_else(|| self.player().up_next())
    }
    pub fn is_playing(&self) -> bool {
        self.remote(|remote| remote.state.playing).unwrap_or_else(|| self.player().is_playing())
    }
    pub fn position(&self) -> f64 {
        self.remote(Remote::position).unwrap_or_else(|| self.player().position())
    }
    pub fn duration(&self) -> f64 {
        self.remote(|remote| remote.state.duration).unwrap_or_else(|| self.player().duration())
    }
    pub fn rate(&self) -> f64 {
        self.remote(|remote| remote.state.rate).unwrap_or_else(|| self.player().rate())
    }
    pub fn volume(&self) -> f64 {
        self.remote(|remote| remote.state.volume).unwrap_or_else(|| self.player().volume())
    }
    pub fn shuffled(&self) -> bool {
        self.remote(|remote| remote.state.shuffle).unwrap_or_else(|| self.player().shuffled())
    }
    pub fn repeat(&self) -> Repeat {
        self.remote(|remote| remote.state.repeat).unwrap_or_else(|| self.player().repeat())
    }
    /// Audio outputs of this computer; none while the sound comes out of another device.
    pub fn devices(&self) -> Vec<mpv::Device> {
        if self.is_remote() { Vec::new() } else { self.player().devices() }
    }
    pub fn device(&self) -> String {
        self.player().device()
    }

    // MARK: Queue control

    pub fn play(&self, items: Vec<Item>, start: usize, shuffled: bool, position: f64) {
        if !self.is_remote() {
            return self.player().play(items, start, shuffled, position);
        }
        let start = start.min(items.len().saturating_sub(1));
        let first = start.saturating_sub(MOST_ITEMS / 10);
        let start = start - first;
        let items: Vec<WireItem> = items[first..].iter().take(MOST_ITEMS).map(WireItem::from).collect();
        self.order(Message::Load { items, start, shuffled, position }, |_| {});
    }

    pub fn play_next(&self, items: Vec<Item>) {
        self.add(items, true);
    }

    pub fn play_later(&self, items: Vec<Item>) {
        self.add(items, false);
    }

    fn add(&self, items: Vec<Item>, next: bool) {
        if !self.is_remote() {
            return if next { self.player().play_next(items) } else { self.player().play_later(items) };
        }
        self.order(Message::Add { items: items.iter().take(MOST_ITEMS).map(WireItem::from).collect(), next }, |_| {});
    }

    pub fn remove_from_up_next(&self, uid: u64) {
        if !self.order_about(uid, |entry| Message::Remove { entry }) {
            self.player().remove_from_up_next(uid);
        }
    }

    pub fn move_in_up_next(&self, uid: u64, target: u64) {
        let to = self.remote(|remote| remote.name_of(target)).flatten().unwrap_or_default();
        if !self.order_about(uid, |entry| Message::Move { entry, to }) {
            self.player().move_in_up_next(uid, target);
        }
    }

    pub fn jump(&self, uid: u64) {
        if !self.order_about(uid, |entry| Message::Jump { entry }) {
            self.player().jump(uid);
        }
    }

    pub fn toggle_shuffle(&self) {
        let on = !self.shuffled();
        if !self.order(Message::Shuffle { on }, |remote| remote.state.shuffle = on) {
            self.player().toggle_shuffle();
        }
    }

    pub fn cycle_repeat(&self) {
        self.set_repeat(match self.repeat() {
            Repeat::Off => Repeat::All,
            Repeat::All => Repeat::One,
            Repeat::One => Repeat::Off,
        });
    }

    pub fn set_repeat(&self, mode: Repeat) {
        if !self.order(Message::Repeat { mode }, |remote| remote.state.repeat = mode) {
            self.player().set_repeat(mode);
        }
    }

    // MARK: Transport

    pub fn toggle(&self) {
        if self.is_playing() { self.pause() } else { self.resume() }
    }

    pub fn resume(&self) {
        if !self.order(Message::Play, |remote| remote.state.playing = remote.current.is_some()) {
            self.player().resume();
        }
    }

    pub fn pause(&self) {
        if !self.order(Message::Pause, |remote| remote.state.playing = false) {
            self.player().pause();
        }
    }

    /// Of this computer. Another one is only paused: stopping it would empty its queue.
    pub fn stop(&self) {
        if self.is_remote() { self.pause() } else { self.player().stop() }
    }

    /// Next song, or 30 seconds ahead in a podcast, like the buttons on screen.
    pub fn forward(&self) {
        if self.current().is_some_and(|item| item.is_podcast()) {
            self.skip(30.0);
        } else if !self.order(Message::Next, |_| {}) {
            self.player().next();
        }
    }

    /// Previous song, or 15 seconds back in a podcast.
    pub fn backward(&self) {
        if self.current().is_some_and(|item| item.is_podcast()) {
            self.skip(-15.0);
        } else if !self.order(Message::Previous, |_| {}) {
            self.player().previous();
        }
    }

    pub fn seek(&self, seconds: f64) {
        if self.order(Message::Seek { position: seconds }, |remote| remote.state.position = seconds) {
            self.emit("seeked");
        } else {
            self.player().seek(seconds);
        }
    }

    pub fn skip(&self, seconds: f64) {
        self.seek((self.position() + seconds).clamp(0.0, self.duration().max(0.0)));
    }

    pub fn set_rate(&self, rate: f64) {
        if !self.order(Message::Rate { value: rate }, |remote| remote.state.rate = rate) {
            self.player().set_rate(rate);
        }
    }

    /// Percent, 0 to 100.
    pub fn set_volume(&self, volume: f64) {
        let volume = volume.clamp(0.0, 100.0);
        if self.is_remote() {
            if volume != self.volume() {
                self.order(Message::Volume { value: volume }, |remote| remote.state.volume = volume);
            }
        } else {
            self.player().set_volume(volume);
        }
    }

    pub fn set_device(&self, name: &str) {
        self.player().set_device(name);
    }

    /// How often "position" fires: often while a scrubber or lyrics are on screen, rarely otherwise.
    pub fn set_position_step(&self, seconds: f64) {
        self.imp().step.set(seconds);
        self.player().set_position_step(seconds);
        self.tick();
    }
}
