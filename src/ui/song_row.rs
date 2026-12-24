//! A song in a list: number or cover, title, artist, favorite and downloaded marks, and its menu.

use super::artwork::{Artwork, Shape};
use super::nav::{self, Route};
use super::{column, icon, menu, text, watch};
use crate::api::subsonic::Song;
use crate::app::app;
use crate::core::i18n::tr;
use adw::prelude::*;
use gtk::glib;
use gtk::subclass::prelude::*;
use std::cell::{Cell, OnceCell, RefCell};

mod imp {
    use super::*;

    pub struct Parts {
        pub number: gtk::Label,
        pub playing: gtk::Image,
        pub artwork: Artwork,
        pub title: gtk::Label,
        pub artist: gtk::Label,
        pub star: gtk::Image,
        pub downloaded: gtk::Image,
    }

    #[derive(Default)]
    pub struct SongRow {
        pub parts: OnceCell<Parts>,
        pub numbered: Cell<bool>,
        pub song: RefCell<Option<Song>>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for SongRow {
        const NAME: &'static str = "DromedarySongRow";
        type Type = super::SongRow;
        type ParentType = gtk::Box;
    }

    impl ObjectImpl for SongRow {}
    impl WidgetImpl for SongRow {}
    impl BoxImpl for SongRow {}
}

glib::wrapper! {
    pub struct SongRow(ObjectSubclass<imp::SongRow>)
        @extends gtk::Box, gtk::Widget,
        @implements gtk::Accessible, gtk::Buildable, gtk::ConstraintTarget, gtk::Orientable;
}

impl SongRow {
    /// `numbered` rows show the track number, for albums; the others show the cover and the artist.
    pub fn new(numbered: bool) -> Self {
        let this: Self = glib::Object::builder().property("spacing", 12).build();
        this.add_css_class("song-row");
        let number = text("", &["dim-label", "numeric"]);
        number.set_xalign(0.5);
        number.set_size_request(28, -1);
        let playing = icon("dromedary-waveform-symbolic", &["accent"]);
        playing.set_size_request(28, -1);
        let artwork = Artwork::new(Shape::Fixed(44), 4.0, "dromedary-note-symbolic");
        let title = text("", &[]);
        let artist = text("", &["dim-label", "small"]);
        let texts = column(2);
        texts.set_valign(gtk::Align::Center);
        texts.set_hexpand(true);
        texts.append(&title);
        if numbered {
            this.add_css_class("numbered");
            this.append(&number);
            this.append(&playing);
        } else {
            this.append(&artwork);
            texts.append(&artist);
        }
        this.append(&texts);
        let star = icon("dromedary-star-filled-symbolic", &["accent", "mark"]);
        let downloaded = icon("dromedary-download-symbolic", &["dim-label", "mark"]);
        this.append(&star);
        this.append(&downloaded);
        let weak = this.downgrade();
        let more = menu::button(move |anchor| weak.upgrade().map(|row| row.menu(anchor)).unwrap_or_default());
        more.add_css_class("dim-label");
        this.append(&more);
        menu::attach(&this, glib::clone!(#[weak] this, #[upgrade_or_default] move |anchor| this.menu(anchor)));

        this.imp().numbered.set(numbered);
        let _ = this.imp().parts.set(imp::Parts { number, playing, artwork, title, artist, star, downloaded });
        watch(&app().player, "track", &this, Self::refresh);
        watch(&app().player, "state", &this, Self::refresh);
        watch(&app().bus, "stars", &this, Self::refresh);
        watch(&app().downloads, "changed", &this, Self::refresh);
        this
    }

    fn parts(&self) -> &imp::Parts {
        self.imp().parts.get().expect("set in new")
    }

    pub fn set_song(&self, song: &Song) {
        let parts = self.parts();
        parts.title.set_label(&song.title);
        if self.imp().numbered.get() {
            parts.number.set_label(&song.track.map(|track| track.to_string()).unwrap_or_default());
        } else {
            parts.artist.set_label(song.artist.as_deref().unwrap_or_default());
            parts.artwork.set_url(app().cover_url(song.cover(), 120));
        }
        self.imp().song.replace(Some(song.clone()));
        self.refresh();
    }

    /// The marks that change while the row is on screen.
    fn refresh(&self) {
        let song = self.imp().song.borrow();
        let Some(song) = &*song else { return };
        let (app, parts) = (app(), self.parts());
        let current = app.player.is_current_song(&song.id);
        if self.imp().numbered.get() {
            parts.number.set_visible(!current);
            parts.playing.set_visible(current);
            if current {
                parts.playing.set_icon_name(Some(if app.player.is_playing() { "dromedary-waveform-symbolic" } else { "dromedary-speaker-symbolic" }));
            }
        } else if current {
            parts.title.add_css_class("accent");
        } else {
            parts.title.remove_css_class("accent");
        }
        parts.star.set_visible(app.is_starred(song));
        parts.downloaded.set_visible(app.downloads.contains(&song.id));
    }

    fn menu(&self, anchor: &gtk::Widget) -> Vec<menu::Entry> {
        self.imp().song.borrow().as_ref().map(|song| song_menu(song, anchor)).unwrap_or_default()
    }
}

pub fn song_menu(song: &Song, anchor: &gtk::Widget) -> Vec<menu::Entry> {
    let app = app();
    let with_song = |action: fn(&Song)| {
        let song = song.clone();
        move || action(&song)
    };
    let mut entries = vec![
        menu::action(tr("Reproducir a continuación"), "dromedary-queue-symbolic", with_song(|song| self::app().play_next([song]))),
        menu::action(tr("Reproducir después"), "dromedary-playlist-symbolic", with_song(|song| self::app().play_later([song]))),
        menu::Entry::Separator,
    ];
    entries.push(if app.is_starred(song) {
        menu::action(tr("Ya no me encanta"), "dromedary-star-filled-symbolic", with_song(|song| self::app().set_song_starred(song.id.clone(), false)))
    } else {
        menu::action(tr("Me encanta"), "dromedary-star-symbolic", with_song(|song| self::app().set_song_starred(song.id.clone(), true)))
    });
    entries.push(if app.downloads.contains(&song.id) {
        menu::action(tr("Eliminar descarga"), "dromedary-trash-symbolic", with_song(|song| self::app().downloads.remove(&song.id)))
    } else {
        menu::action(tr("Descargar"), "dromedary-download-symbolic", with_song(|song| self::app().downloads.download([song])))
    });
    let album = song.album_id.clone().map(|id| (tr("Ir al álbum"), "dromedary-album-symbolic", Route::Album(id)));
    let artist = song.artist_id.clone().map(|id| (tr("Ir al artista"), "dromedary-microphone-symbolic", Route::Artist(id)));
    if album.is_some() || artist.is_some() {
        entries.push(menu::Entry::Separator);
    }
    for (label, icon, route) in album.into_iter().chain(artist) {
        entries.push(menu::action(label, icon, glib::clone!(#[weak] anchor, move || nav::open(&anchor, route.clone()))));
    }
    entries
}
