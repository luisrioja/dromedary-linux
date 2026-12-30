//! App-wide state: settings, service clients, player and downloads. Lives on the GTK thread.

pub mod appearance;
pub mod commands;
pub mod devices;
pub mod downloads;
pub mod links;
pub mod omarchy;
pub mod podcasts;
pub mod session;

use crate::api::audiobookshelf::{Audiobookshelf, Episode};
use crate::api::lidarr::Lidarr;
use crate::api::subsonic::{Song, Station, Subsonic};
use crate::core::config::{Config, Server, Service, State};
use crate::core::http::{Error, Result};
use crate::core::i18n::tr;
use crate::core::{background, secrets};
use crate::player::item::{Item, Source};
use crate::player::deck::Deck;
use crate::player::{Player, Progress};
use devices::Devices;
use downloads::Downloads;
use links::Links;
use gtk::glib;
use gtk::glib::prelude::*;
use gtk::glib::subclass::prelude::*;
use std::cell::{Cell, OnceCell, RefCell};
use std::collections::HashMap;
use std::future::Future;
use std::time::Duration;

mod imp {
    use super::*;
    use gtk::glib::subclass::Signal;
    use std::sync::OnceLock;

    #[derive(Default)]
    pub struct Bus;

    #[glib::object_subclass]
    impl ObjectSubclass for Bus {
        const NAME: &'static str = "DromedaryBus";
        type Type = super::Bus;
    }

    impl ObjectImpl for Bus {
        fn signals() -> &'static [Signal] {
            static SIGNALS: OnceLock<Vec<Signal>> = OnceLock::new();
            SIGNALS.get_or_init(|| {
                let plain = ["servers", "pins", "stars", "notifications", "reload", "devices"].map(|name| Signal::builder(name).build());
                let text = Signal::builder("toast").param_types([String::static_type()]).build();
                plain.into_iter().chain([text]).collect()
            })
        }
    }
}

glib::wrapper! {
    /// Announces changes in the parts of `App` that aren't GObjects themselves.
    pub struct Bus(ObjectSubclass<imp::Bus>);
}

pub struct App {
    pub config: RefCell<Config>,
    pub state: RefCell<State>,
    /// The player of this computer.
    pub player: Player,
    /// What the interface controls: that player, or another device's.
    pub deck: Deck,
    pub downloads: Downloads,
    pub devices: Devices,
    pub links: Links,
    pub bus: Bus,
    pub demo: bool,
    subsonic: RefCell<Option<Subsonic>>,
    lidarr: RefCell<Option<Lidarr>>,
    audiobookshelf: RefCell<Option<Audiobookshelf>>,
    /// Favorites changed in this session, on top of what each loaded song says.
    stars: RefCell<HashMap<String, bool>>,
    /// Set once the keyring has answered and the clients exist.
    ready: Cell<bool>,
}

thread_local! {
    static APP: OnceCell<&'static App> = const { OnceCell::new() };
}

pub const DEMO_SERVER: &str = "https://demo.navidrome.org";

/// The one instance, which lives as long as the process.
pub fn app() -> &'static App {
    APP.with(|cell| *cell.get().expect("App::start runs first"))
}

/// Runs a future on the GTK thread until it ends.
pub fn spawn(future: impl Future<Output = ()> + 'static) {
    glib::spawn_future_local(future);
}

impl App {
    pub fn start(demo: bool) -> &'static App {
        let state = State::load();
        let player = Player::new(state.volume, &state.audio_device);
        let this: &'static App = Box::leak(Box::new(App {
            config: RefCell::new(Config::load()),
            deck: Deck::new(&player, links::dress),
            player,
            state: RefCell::new(state),
            downloads: Downloads::load(),
            devices: Devices::default(),
            links: Links::default(),
            bus: glib::Object::new(),
            demo,
            subsonic: RefCell::default(),
            lidarr: RefCell::default(),
            audiobookshelf: RefCell::default(),
            stars: RefCell::default(),
            ready: Cell::new(false),
        }));
        APP.with(|cell| assert!(cell.set(this).is_ok()));
        this.player.set_progress_handler(|item, progress| app().handle_progress(item, progress));
        // Play downloaded files from disk when available.
        this.player.set_url_resolver(|item| {
            let local = (item.source == Source::Song).then(|| app().downloads.local_path(&item.id)).flatten();
            local.map_or_else(|| item.stream_url.clone(), |path| path.to_string_lossy().into_owned())
        });
        this.player.connect_local("failed", false, |values| {
            let text = values[1].get::<String>().unwrap_or_default();
            app().toast(&text);
            None
        });
        session::keep_saved(this);
        devices::start(this);
        links::start(this);
        this
    }

    // MARK: Services

    pub async fn reload_clients(&self) {
        if self.demo {
            let url = std::env::var("DROMEDARY_DEMO_URL").unwrap_or_else(|_| DEMO_SERVER.into());
            let server = Server { url, username: "demo".into() };
            self.subsonic.replace(Subsonic::new(&server, "demo"));
        } else {
            let servers = self.config.borrow().servers.clone();
            let secret = async |service: Service| match servers.get(&service) {
                Some(server) => secrets::get(service).await.map(|secret| (server.clone(), secret)),
                None => None,
            };
            let navidrome = secret(Service::Navidrome).await;
            let lidarr = secret(Service::Lidarr).await;
            let audiobookshelf = secret(Service::Audiobookshelf).await;
            self.subsonic.replace(navidrome.and_then(|(server, password)| Subsonic::new(&server, &password)));
            self.lidarr.replace(lidarr.and_then(|(server, key)| Lidarr::new(&server, &key)));
            self.audiobookshelf.replace(audiobookshelf.and_then(|(server, password)| Audiobookshelf::new(&server, &password)));
        }
        if !self.ready.replace(true) {
            app().links.restart();
        }
        self.bus.emit_by_name::<()>("servers", &[]);
    }

    /// Commands can arrive from the terminal before the keyring has answered.
    pub async fn wait_until_ready(&self) {
        for _ in 0..1200 {
            if self.ready.get() {
                return;
            }
            glib::timeout_future(Duration::from_millis(25)).await;
        }
    }

    pub fn is_ready(&self) -> bool {
        self.ready.get()
    }

    pub fn has(&self, service: Service) -> bool {
        match service {
            Service::Navidrome => self.subsonic.borrow().is_some(),
            Service::Lidarr => self.lidarr.borrow().is_some(),
            Service::Audiobookshelf => self.audiobookshelf.borrow().is_some(),
        }
    }

    pub fn subsonic(&self) -> Result<Subsonic> {
        self.subsonic.borrow().clone().ok_or(Error::NotConfigured("Navidrome"))
    }
    pub fn lidarr(&self) -> Result<Lidarr> {
        self.lidarr.borrow().clone().ok_or(Error::NotConfigured("Lidarr"))
    }
    pub fn audiobookshelf(&self) -> Result<Audiobookshelf> {
        self.audiobookshelf.borrow().clone().ok_or(Error::NotConfigured("Audiobookshelf"))
    }

    /// Checks a server before saving it.
    pub async fn test(service: Service, server: Server, secret: String) -> Result<()> {
        background(async move {
            match service {
                Service::Navidrome => Subsonic::new(&server, &secret).ok_or(Error::InvalidUrl)?.ping().await,
                Service::Lidarr => Lidarr::new(&server, &secret).ok_or(Error::InvalidUrl)?.status().await,
                Service::Audiobookshelf => Audiobookshelf::new(&server, &secret).ok_or(Error::InvalidUrl)?.login().await,
            }
        })
        .await
    }

    pub fn cover_url(&self, id: Option<&str>, size: u32) -> Option<String> {
        self.subsonic.borrow().as_ref()?.cover_url(id?, size)
    }

    // MARK: Settings

    pub fn update_config(&self, change: impl FnOnce(&mut Config)) {
        change(&mut self.config.borrow_mut());
        self.config.borrow().save();
    }

    pub fn update_state(&self, change: impl FnOnce(&mut State)) {
        change(&mut self.state.borrow_mut());
        self.state.borrow().save();
    }

    pub fn toast(&self, text: &str) {
        self.bus.emit_by_name::<()>("toast", &[&text.to_owned()]);
    }

    // MARK: Playback

    pub fn item_for(&self, song: &Song) -> Option<Item> {
        let subsonic = self.subsonic.borrow();
        let subsonic = subsonic.as_ref()?;
        Some(Item {
            id: song.id.clone(),
            source: Source::Song,
            title: song.title.clone(),
            subtitle: song.artist.clone().unwrap_or_default(),
            album_title: song.album.clone(),
            duration: song.duration.map(f64::from),
            album_id: song.album_id.clone(),
            artist_id: song.artist_id.clone(),
            cover_id: song.cover().map(str::to_owned),
            starred: self.is_starred(song),
            stream_url: subsonic.stream_url(&song.id, self.config.borrow().max_bit_rate)?,
            artwork_url: song.cover().and_then(|cover| subsonic.cover_url(cover, 600)),
        })
    }

    fn items<'a>(&self, songs: impl IntoIterator<Item = &'a Song>) -> Vec<Item> {
        songs.into_iter().filter_map(|song| self.item_for(song)).collect()
    }

    pub fn play<'a>(&self, songs: impl IntoIterator<Item = &'a Song>, start: usize, shuffled: bool) {
        self.deck.play(self.items(songs), start, shuffled, 0.0);
    }

    pub fn play_from(&self, songs: &[Song], start: usize, position: f64) {
        self.player.play(self.items(songs), start, false, position);
    }

    pub fn play_next<'a>(&self, songs: impl IntoIterator<Item = &'a Song>) {
        self.deck.play_next(self.items(songs));
    }

    pub fn play_later<'a>(&self, songs: impl IntoIterator<Item = &'a Song>) {
        self.deck.play_later(self.items(songs));
    }

    pub fn play_station(&self, station: &Station) {
        self.update_state(|state| state.last_station = station.id.clone());
        let item = Item {
            id: station.id.clone(),
            source: Source::Radio,
            title: station.name.clone(),
            subtitle: tr("Radio").into(),
            album_title: None,
            duration: None,
            album_id: None,
            artist_id: None,
            cover_id: None,
            starred: false,
            stream_url: station.stream_url.clone(),
            artwork_url: None,
        };
        self.deck.play(vec![item], 0, false, 0.0);
    }

    pub async fn play_episode(&self, episode: Episode, podcast: String, podcast_title: String, resume_at: f64) {
        let result = async {
            let client = self.audiobookshelf()?;
            let cover = client.cover_url(&podcast);
            let (for_url, id) = (episode.clone(), podcast.clone());
            let url = background(async move { client.stream_url(&id, &for_url).await }).await?;
            Ok::<_, Error>((url, cover))
        };
        match result.await {
            Ok((stream_url, artwork_url)) => {
                let item = Item {
                    duration: Some(episode.total_duration()),
                    id: episode.id,
                    source: Source::Podcast,
                    title: episode.title,
                    subtitle: podcast_title,
                    album_title: None,
                    album_id: None,
                    artist_id: None,
                    cover_id: Some(podcast),
                    starred: false,
                    stream_url,
                    artwork_url,
                };
                self.deck.play(vec![item], 0, false, resume_at);
            }
            Err(error) => self.toast(&error.to_string()),
        }
    }

    fn handle_progress(&self, item: &Item, progress: Progress) {
        match item.source {
            Source::Song => match progress {
                Progress::Started => self.devices.announce(&item.id),
                Progress::Scrobble => {
                    let (Ok(client), id, name) = (self.subsonic(), item.id.clone(), self.devices.client_name()) else { return };
                    devices::in_order(async move { client.scrobble(&name, &id, true).await });
                }
                Progress::Position(_) | Progress::Finished => {}
            },
            Source::Podcast => {
                let duration = if self.player.duration() > 0.0 { self.player.duration() } else { item.duration.unwrap_or(0.0) };
                let (position, finished) = match progress {
                    Progress::Position(position) => (position, false),
                    Progress::Finished => (duration, true),
                    Progress::Started | Progress::Scrobble => return,
                };
                let (Ok(client), Some(podcast)) = (self.audiobookshelf(), item.cover_id.clone()) else { return };
                let id = item.id.clone();
                crate::core::RUNTIME.spawn(async move { client.update_progress(&podcast, &id, position, duration, finished).await });
            }
            Source::Radio => {}
        }
    }

    // MARK: Favorites

    pub fn is_starred(&self, song: &Song) -> bool {
        self.stars.borrow().get(&song.id).copied().unwrap_or(song.starred.0.is_some())
    }

    pub fn is_item_starred(&self, item: &Item) -> bool {
        self.stars.borrow().get(&item.id).copied().unwrap_or(item.starred)
    }

    /// Shows the change at once and takes it back if the server refuses.
    pub fn set_song_starred(&self, id: String, starred: bool) {
        let Ok(client) = self.subsonic() else { return };
        self.stars.borrow_mut().insert(id.clone(), starred);
        self.bus.emit_by_name::<()>("stars", &[]);
        spawn(async move {
            let song = id.clone();
            if let Err(error) = background(async move { client.set_starred(starred, "id", &song).await }).await {
                app().stars.borrow_mut().insert(id, !starred);
                app().bus.emit_by_name::<()>("stars", &[]);
                app().toast(&error.to_string());
            }
        });
    }

    pub fn star_album(&self, id: String) {
        let Ok(client) = self.subsonic() else { return };
        spawn(async move {
            match background(async move { client.set_starred(true, "albumId", &id).await }).await {
                Ok(()) => app().toast(tr("Añadido a Favoritos")),
                Err(error) => app().toast(&error.to_string()),
            }
        });
    }

    // MARK: Pinned playlists and podcast alerts

    pub fn is_pinned(&self, id: &str) -> bool {
        self.config.borrow().pinned_playlists.iter().any(|pinned| pinned == id)
    }

    fn change_pins(&self, change: impl FnOnce(&mut Vec<String>)) {
        self.update_config(|config| change(&mut config.pinned_playlists));
        self.bus.emit_by_name::<()>("pins", &[]);
    }

    pub fn toggle_pin(&self, id: &str) {
        self.change_pins(|pins| match pins.iter().position(|pinned| pinned == id) {
            Some(index) => drop(pins.remove(index)),
            None => pins.push(id.into()),
        });
    }

    pub fn move_pin(&self, id: &str, offset: isize) {
        self.change_pins(|pins| {
            if let Some(index) = pins.iter().position(|pinned| pinned == id) {
                let target = index.saturating_add_signed(offset).min(pins.len() - 1);
                let pin = pins.remove(index);
                pins.insert(target, pin);
            }
        });
    }

    /// Forgets pins whose playlist is gone from the server.
    pub fn prune_pins(&self, exists: impl Fn(&str) -> bool) {
        if self.config.borrow().pinned_playlists.iter().any(|id| !exists(id)) {
            self.update_config(|config| config.pinned_playlists.retain(|id| exists(id)));
        }
    }

    pub fn notifies(&self, podcast: &str) -> bool {
        self.config.borrow().notify_podcasts.iter().any(|id| id == podcast)
    }

    pub fn toggle_notifications(&self, podcast: &str) {
        self.update_config(|config| match config.notify_podcasts.iter().position(|id| id == podcast) {
            Some(index) => drop(config.notify_podcasts.remove(index)),
            None => config.notify_podcasts.push(podcast.into()),
        });
        self.bus.emit_by_name::<()>("notifications", &[]);
    }
}
