//! MPRIS over GLib's own D-Bus: media keys, `playerctl`, Waybar, hyprlock and headphone buttons.

use super::deck::Deck;
use super::queue::Repeat;
use crate::core::RUNTIME;
use crate::ui::artwork;
use gtk::gio;
use gtk::glib;
use gtk::glib::variant::{ObjectPath, ToVariant};
use gtk::glib::{Variant, VariantDict};
use gtk::prelude::*;
use std::cell::{Cell, RefCell};
use std::rc::Rc;

const PATH: &str = "/org/mpris/MediaPlayer2";
const NAME: &str = "org.mpris.MediaPlayer2.dromedary";
const ROOT: &str = "org.mpris.MediaPlayer2";
const PLAYER: &str = "org.mpris.MediaPlayer2.Player";
const NO_TRACK: &str = "/org/mpris/MediaPlayer2/TrackList/NoTrack";

const XML: &str = r#"<node>
  <interface name="org.mpris.MediaPlayer2">
    <method name="Raise"/>
    <method name="Quit"/>
    <property name="CanQuit" type="b" access="read"/>
    <property name="CanRaise" type="b" access="read"/>
    <property name="HasTrackList" type="b" access="read"/>
    <property name="Identity" type="s" access="read"/>
    <property name="DesktopEntry" type="s" access="read"/>
    <property name="SupportedUriSchemes" type="as" access="read"/>
    <property name="SupportedMimeTypes" type="as" access="read"/>
  </interface>
  <interface name="org.mpris.MediaPlayer2.Player">
    <method name="Next"/>
    <method name="Previous"/>
    <method name="Pause"/>
    <method name="PlayPause"/>
    <method name="Stop"/>
    <method name="Play"/>
    <method name="Seek"><arg direction="in" type="x" name="Offset"/></method>
    <method name="SetPosition"><arg direction="in" type="o" name="TrackId"/><arg direction="in" type="x" name="Position"/></method>
    <method name="OpenUri"><arg direction="in" type="s" name="Uri"/></method>
    <signal name="Seeked"><arg type="x" name="Position"/></signal>
    <property name="PlaybackStatus" type="s" access="read"/>
    <property name="LoopStatus" type="s" access="readwrite"/>
    <property name="Rate" type="d" access="readwrite"/>
    <property name="Shuffle" type="b" access="readwrite"/>
    <property name="Metadata" type="a{sv}" access="read"/>
    <property name="Volume" type="d" access="readwrite"/>
    <property name="Position" type="x" access="read"/>
    <property name="MinimumRate" type="d" access="read"/>
    <property name="MaximumRate" type="d" access="read"/>
    <property name="CanGoNext" type="b" access="read"/>
    <property name="CanGoPrevious" type="b" access="read"/>
    <property name="CanPlay" type="b" access="read"/>
    <property name="CanPause" type="b" access="read"/>
    <property name="CanSeek" type="b" access="read"/>
    <property name="CanControl" type="b" access="read"/>
  </interface>
</node>"#;

struct Mpris {
    player: Deck,
    connection: gio::DBusConnection,
    /// A local file: the server's artwork URL carries credentials, and the bus is not private.
    art: RefCell<Option<(u64, String)>>,
    pending: Cell<bool>,
    /// The state of each property as last announced, so only real changes go out.
    announced: RefCell<Vec<(&'static str, Variant)>>,
}

fn micros(seconds: f64) -> i64 {
    (seconds * 1e6) as i64
}

/// `raise` presents the window and `restore` resumes the saved session when nothing is loaded.
pub fn export(player: &Deck, connection: &gio::DBusConnection, raise: impl Fn() + 'static, quit: impl Fn() + 'static, restore: impl Fn() + 'static) {
    let Ok(node) = gio::DBusNodeInfo::for_xml(XML) else { return };
    let mpris = Rc::new(Mpris {
        player: player.clone(),
        connection: connection.clone(),
        art: RefCell::default(),
        pending: Cell::new(false),
        announced: RefCell::default(),
    });

    let root = node.lookup_interface(ROOT).expect("declared above");
    let registered = connection
        .register_object(PATH, &root)
        .method_call(move |_, _, _, _, method, _, invocation| {
            match method {
                "Raise" => raise(),
                "Quit" => quit(),
                _ => {}
            }
            invocation.return_value(None);
        })
        .property(|_, _, _, _, name| root_property(name))
        .build();
    if let Err(error) = registered {
        eprintln!("dromedary: MPRIS: {error}");
    }

    let interface = node.lookup_interface(PLAYER).expect("declared above");
    let (calls, reads, writes) = (mpris.clone(), mpris.clone(), mpris.clone());
    let registered = connection
        .register_object(PATH, &interface)
        .method_call(move |_, _, _, _, method, parameters, invocation| {
            calls.call(method, &parameters, &restore);
            invocation.return_value(None);
        })
        .property(move |_, _, _, _, name| reads.property(name))
        .set_property(move |_, _, _, _, name, value| writes.set_property(name, &value))
        .build();
    if let Err(error) = registered {
        eprintln!("dromedary: MPRIS: {error}");
    }
    gio::bus_own_name_on_connection(connection, NAME, gio::BusNameOwnerFlags::NONE, |_, _| {}, |_, _| {});

    let track = mpris.clone();
    player.connect_local("track", false, move |_| {
        track.load_art();
        track.changed();
        None
    });
    let state = mpris.clone();
    player.connect_local("state", false, move |_| {
        state.changed();
        None
    });
    player.connect_local("seeked", false, move |_| {
        let position = (micros(mpris.player.position()),).to_variant();
        let _ = mpris.connection.emit_signal(None, PATH, PLAYER, "Seeked", Some(&position));
        mpris.changed();
        None
    });
}

fn root_property(name: &str) -> Variant {
    match name {
        "CanQuit" | "CanRaise" => true.to_variant(),
        "Identity" => "Dromedary".to_variant(),
        "DesktopEntry" => crate::APP_ID.to_variant(),
        "SupportedUriSchemes" | "SupportedMimeTypes" => Vec::<String>::new().to_variant(),
        _ => false.to_variant(),
    }
}

const ANNOUNCED: [&str; 10] = [
    "PlaybackStatus", "LoopStatus", "Rate", "Shuffle", "Metadata", "Volume", "CanGoNext", "CanGoPrevious", "CanPlay", "CanSeek",
];

impl Mpris {
    fn call(&self, method: &str, parameters: &Variant, restore: &dyn Fn()) {
        let player = &self.player;
        if player.current().is_none() {
            if matches!(method, "Play" | "PlayPause") {
                restore();
            }
            return;
        }
        match method {
            "Next" => player.forward(),
            "Previous" => player.backward(),
            "Pause" => player.pause(),
            "PlayPause" => player.toggle(),
            "Stop" => player.stop(),
            "Play" => player.resume(),
            "Seek" => {
                if let Some((offset,)) = parameters.get::<(i64,)>() {
                    player.skip(offset as f64 / 1e6);
                }
            }
            "SetPosition" => {
                if let Some((track, position)) = parameters.get::<(ObjectPath, i64)>() {
                    let seconds = position as f64 / 1e6;
                    // The spec asks to ignore stale tracks and positions out of range.
                    if track.as_str() == self.track_id() && (0.0..=player.duration()).contains(&seconds) {
                        player.seek(seconds);
                    }
                }
            }
            _ => {}
        }
    }

    fn track_id(&self) -> String {
        self.player.current_uid().map_or_else(|| NO_TRACK.into(), |uid| format!("/com/luisrioja/Dromedary/track/{uid}"))
    }

    fn property(&self, name: &str) -> Variant {
        let player = &self.player;
        let current = player.current();
        let live = current.as_ref().is_some_and(|item| item.is_live());
        match name {
            "PlaybackStatus" => match (&current, player.is_playing()) {
                (None, _) => "Stopped",
                (_, true) => "Playing",
                (_, false) => "Paused",
            }
            .to_variant(),
            "LoopStatus" => match player.repeat() {
                Repeat::Off => "None",
                Repeat::All => "Playlist",
                Repeat::One => "Track",
            }
            .to_variant(),
            "Rate" => player.rate().to_variant(),
            "Shuffle" => player.shuffled().to_variant(),
            "Metadata" => self.metadata(),
            "Volume" => (player.volume() / 100.0).to_variant(),
            "Position" => micros(player.position()).to_variant(),
            "MinimumRate" => 0.25.to_variant(),
            "MaximumRate" => 4.0.to_variant(),
            "CanGoNext" | "CanGoPrevious" | "CanSeek" => (current.is_some() && !live).to_variant(),
            // Always: with nothing loaded, "play" picks up the last session.
            _ => true.to_variant(),
        }
    }

    fn metadata(&self) -> Variant {
        let dict = VariantDict::new(None);
        if let Ok(path) = ObjectPath::try_from(self.track_id()) {
            dict.insert_value("mpris:trackid", &path.to_variant());
        }
        if let Some(item) = self.player.current() {
            dict.insert("xesam:title", item.title.as_str());
            if !item.subtitle.is_empty() {
                dict.insert("xesam:artist", vec![item.subtitle.clone()]);
            }
            if let Some(album) = &item.album_title {
                dict.insert("xesam:album", album.as_str());
            }
            if self.player.duration() > 0.0 && !item.is_live() {
                dict.insert("mpris:length", micros(self.player.duration()));
            }
            if let Some((uid, art)) = &*self.art.borrow()
                && Some(*uid) == self.player.current_uid()
            {
                dict.insert("mpris:artUrl", art.as_str());
            }
        }
        dict.end()
    }

    fn set_property(&self, name: &str, value: &Variant) -> bool {
        let player = &self.player;
        match name {
            "LoopStatus" => player.set_repeat(match value.str() {
                Some("Track") => Repeat::One,
                Some("Playlist") => Repeat::All,
                _ => Repeat::Off,
            }),
            "Shuffle" if value.get::<bool>() != Some(player.shuffled()) => player.toggle_shuffle(),
            "Volume" => player.set_volume(value.get::<f64>().unwrap_or(1.0) * 100.0),
            "Rate" => player.set_rate(value.get::<f64>().unwrap_or(1.0)),
            _ => {}
        }
        true
    }

    /// Announces what changed, once per main loop turn however many signals fired.
    fn changed(self: &Rc<Self>) {
        if self.pending.replace(true) {
            return;
        }
        let this = self.clone();
        glib::idle_add_local_once(move || {
            this.pending.set(false);
            let now: Vec<_> = ANNOUNCED.iter().map(|&name| (name, this.property(name))).collect();
            let changes = VariantDict::new(None);
            let mut any = false;
            for (index, (name, value)) in now.iter().enumerate() {
                if this.announced.borrow().get(index).is_none_or(|(_, old)| old != value) {
                    changes.insert_value(name, value);
                    any = true;
                }
            }
            this.announced.replace(now);
            if any {
                let body = Variant::tuple_from_iter([PLAYER.to_variant(), changes.end(), Vec::<String>::new().to_variant()]);
                let _ = this.connection.emit_signal(None, PATH, "org.freedesktop.DBus.Properties", "PropertiesChanged", Some(&body));
            }
        });
    }

    fn load_art(self: &Rc<Self>) {
        let (Some(uid), Some(url)) = (self.player.current_uid(), self.player.current().and_then(|item| item.artwork_url.clone())) else { return };
        let this = self.clone();
        glib::spawn_future_local(async move {
            let file = RUNTIME.spawn(async move { artwork::local_file(&url).await }).await.ok().flatten();
            if let Some(file) = file {
                this.art.replace(Some((uid, gio::File::for_path(file).uri().into())));
                this.changed();
            }
        });
    }
}
