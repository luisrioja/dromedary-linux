//! Lidarr's artist and album pages.

use super::{add, album_row, joined};
use crate::api::lidarr::{Album, Artist};
use crate::app::{app, spawn};
use crate::core::i18n::{tr, trf, trn};
use crate::core::{background, format};
use crate::ui::artwork::{Artwork, Shape};
use crate::ui::detail::{big_cover, text_link};
use crate::ui::loadable::spinner;
use crate::ui::nav::{self, Page, Route};
use crate::ui::{cards, centered, column, icon, paragraph, row, section_title, text, wide_button, With};
use adw::prelude::*;
use gtk::glib;
use std::cell::RefCell;
use std::rc::Rc;

fn replace_children(container: &gtk::Box, children: impl IntoIterator<Item = gtk::Widget>) {
    while let Some(child) = container.first_child() {
        container.remove(&child);
    }
    children.into_iter().for_each(|child| container.append(&child));
}

fn message_label() -> gtk::Label {
    let label = centered(paragraph("", &["dim-label", "small"], -1));
    label.set_visible(false);
    label
}

fn show_message(label: &gtk::Label, message: &str) {
    label.set_label(message);
    label.set_visible(true);
}

// MARK: Artist

struct ArtistPage {
    artist: RefCell<Artist>,
    action: adw::Bin,
    message: gtk::Label,
    albums: gtk::Box,
}

pub fn artist(artist: Artist) -> Page {
    let artwork = Artwork::new(Shape::Fixed(180), f32::MAX, cards::MICROPHONE).with_url(cards::lidarr_poster(&artist));
    artwork.set_halign(gtk::Align::Center);
    let genres = artist.genres.iter().take(3).cloned().collect::<Vec<_>>().join(", ");
    let (action, message, albums) = (adw::Bin::new(), message_label(), column(24).with(&spinner()));
    let header = column(10)
        .with(&artwork)
        .with(&centered(paragraph(&artist.artist_name, &["title-text"], 3)))
        .with(&centered(text(&joined([artist.artist_type.clone(), Some(genres)]), &["dim-label"])))
        .with(&action)
        .with(&message);
    if let Some(overview) = artist.overview.as_deref().filter(|overview| !overview.is_empty()) {
        header.append(&paragraph(overview, &["dim-label"], 6));
    }
    let content = cards::page([cards::margins(&header), cards::margins(&albums)]);
    let page = Page::new(&artist.artist_name, &content);
    let this = Rc::new(ArtistPage { artist: RefCell::new(artist), action, message, albums });
    this.show_action();
    this.load_albums();
    let owner = RefCell::new(Some(this));
    content.connect_destroy(move |_| drop(owner.take()));
    page
}

impl ArtistPage {
    fn show_action(self: &Rc<Self>) {
        let button = if self.artist.borrow().in_library() {
            let button = wide_button("dromedary-search-symbolic", tr("Buscar álbumes que faltan"), &["tinted"]);
            button.connect_clicked(glib::clone!(#[weak(rename_to = this)] self, move |_| this.search_all()));
            button
        } else {
            let button = wide_button("dromedary-plus-symbolic", tr("Añadir artista a Lidarr"), &["suggested-action"]);
            button.connect_clicked(glib::clone!(#[weak(rename_to = this)] self, move |button| {
                let target = add::Target::Artist(this.artist.borrow().clone());
                add::present(button, target, true, glib::clone!(#[weak] this, move |added| {
                    if let add::Target::Artist(artist) = added {
                        this.artist.replace(artist);
                    }
                    show_message(&this.message, tr("Artista añadido. Lidarr empezará a buscar."));
                    this.show_action();
                    this.load_albums();
                }));
            }));
            button
        };
        self.action.set_child(Some(&button));
    }

    fn search_all(self: &Rc<Self>) {
        let (id, this) = (self.artist.borrow().id, Rc::downgrade(self));
        spawn(async move {
            let result = async {
                let client = app().lidarr()?;
                background(async move { client.search_artist(id).await }).await
            };
            let result = result.await;
            if let Some(this) = this.upgrade() {
                show_message(&this.message, &result.map_or_else(|error| error.to_string(), |()| tr("Búsqueda enviada a Lidarr.").into()));
            }
        });
    }

    fn load_albums(self: &Rc<Self>) {
        let (artist, this) = (self.artist.borrow().clone(), Rc::downgrade(self));
        spawn(async move {
            let Ok(client) = app().lidarr() else { return };
            let result = background(async move { client.albums(&artist).await }).await;
            let Some(this) = this.upgrade() else { return };
            match result {
                Ok(albums) => replace_children(&this.albums, groups(albums)),
                Err(error) => {
                    replace_children(&this.albums, []);
                    show_message(&this.message, &error.to_string());
                }
            }
        });
    }
}

/// Albums first, then shorter releases; newest first within each kind.
fn groups(mut albums: Vec<Album>) -> Vec<gtk::Widget> {
    albums.sort_by_key(|album| std::cmp::Reverse(album.release_date.0));
    let kinds: [(&str, &str); 5] =
        [("Album", tr("Álbumes")), ("EP", "EP"), ("Single", tr("Sencillos")), ("Broadcast", tr("Emisiones")), ("Other", tr("Otros"))];
    let kind = |album: &Album| {
        let name = album.album_type.as_deref().unwrap_or("Other");
        if kinds.iter().any(|(kind, _)| *kind == name) { name.to_owned() } else { "Other".to_owned() }
    };
    kinds
        .iter()
        .filter_map(|(id, title)| {
            let rows: Vec<_> = albums.iter().filter(|album| kind(album) == *id).map(album_row).collect();
            (!rows.is_empty()).then(|| column(8).with(&section_title(title)).with(&column(0).with_all(rows)).upcast())
        })
        .collect()
}

// MARK: Album

struct AlbumPage {
    album: RefCell<Album>,
    details: gtk::Label,
    status: adw::Bin,
    buttons: gtk::Box,
    message: gtk::Label,
    more: gtk::Box,
}

pub fn album(album: Album) -> Page {
    let artist = album.artist.clone().map(|artist| Route::LidarrArtist(Box::new(artist)));
    let (details, status, buttons, message, more) = (centered(text("", &["details"])), adw::Bin::new(), column(10), message_label(), column(24));
    buttons.set_margin_top(6);
    let header = column(8)
        .with(&big_cover(260, cards::NOTE, cards::lidarr_cover(&album)))
        .with(&centered(paragraph(&album.title, &["title-text"], 3)))
        .with(&text_link(album.artist_name(), artist))
        .with(&details)
        .with(&status)
        .with(&buttons)
        .with(&message);
    let content = cards::page([cards::margins(&header), cards::margins(&more)]);
    let page = Page::new(&album.title, &content);
    let this = Rc::new(AlbumPage { album: RefCell::new(album), details, status, buttons, message, more });
    this.show();
    this.refresh();
    let owner = RefCell::new(Some(this));
    content.connect_destroy(move |_| drop(owner.take()));
    page
}

impl AlbumPage {
    fn show(self: &Rc<Self>) {
        let album = self.album.borrow();
        let tracks = album.statistics.as_ref().and_then(|statistics| statistics.total_track_count);
        self.details.set_label(&joined([
            album.album_type.clone(),
            album.release_date.0.map(format::year),
            tracks.map(|count| trn("%lld canciones", count, &[])),
            album.duration.map(|milliseconds| format::playback_time(milliseconds as f64 / 1000.0)),
        ]));

        let status = if album.downloaded() {
            Some(("dromedary-check-circle-symbolic", "success", tr("En tu biblioteca").to_owned()))
        } else if album.in_library() && album.monitored {
            Some(("dromedary-clock-symbolic", "warning", trf("Monitorizado · %lld%% descargado", &[&(album.percent() as i64)])))
        } else if album.in_library() {
            Some(("dromedary-clock-symbolic", "warning", tr("En Lidarr, sin monitorizar").to_owned()))
        } else {
            None
        };
        let line = status.map(|(name, class, label)| {
            let line = row(6).with(&icon(name, &[class])).with(&text(&label, &[class, "small"]));
            line.set_halign(gtk::Align::Center);
            line
        });
        self.status.set_child(line.as_ref());

        let title = if album.downloaded() { tr("Buscar mejor calidad") } else { tr("Descargar") };
        let download = wide_button("dromedary-download-symbolic", title, &["suggested-action"]);
        download.connect_clicked(glib::clone!(#[weak(rename_to = this)] self, move |button| this.download(button)));
        let interactive = wide_button("dromedary-sliders-symbolic", tr("Búsqueda interactiva"), &["tinted"]);
        interactive.connect_clicked(glib::clone!(#[weak(rename_to = this)] self, move |button| this.interactive(button)));
        replace_children(&self.buttons, [download.upcast(), interactive.upcast()]);

        let mut more: Vec<gtk::Widget> = Vec::new();
        if let Some(overview) = album.overview.as_deref().filter(|overview| !overview.is_empty()) {
            more.push(column(8).with(&section_title(tr("Información"))).with(&paragraph(overview, &["dim-label"], -1)).upcast());
        }
        if !album.releases.is_empty() {
            let rows = album.releases.iter().map(|release| {
                let details = joined([
                    release.format.clone(),
                    release.track_count.map(|count| trn("%lld pistas", count, &[])),
                    release.country.first().cloned(),
                    release.label.first().cloned(),
                ]);
                let title = release.title.as_deref().unwrap_or(&album.title);
                let row = column(2).with(&text(title, &[])).with(&text(&details, &["dim-label", "small"]));
                row.add_css_class("queue-row");
                row
            });
            more.push(column(8).with(&section_title(tr("Ediciones"))).with(&column(0).with_all(rows)).upcast());
        }
        replace_children(&self.more, more);
    }

    /// The search result may be older than what Lidarr knows now.
    fn refresh(self: &Rc<Self>) {
        let id = self.album.borrow().id;
        if id <= 0 {
            return;
        }
        let this = Rc::downgrade(self);
        spawn(async move {
            let Ok(client) = app().lidarr() else { return };
            let fresh = background(async move { client.album(id).await }).await;
            if let (Some(this), Ok(fresh)) = (this.upgrade(), fresh)
                && *this.album.borrow() != fresh
            {
                this.album.replace(fresh);
                this.show();
            }
        });
    }

    fn download(self: &Rc<Self>, button: &gtk::Button) {
        if !self.album.borrow().in_library() {
            return self.add(button, true);
        }
        let (id, this) = (self.album.borrow().id, Rc::downgrade(self));
        self.buttons.set_sensitive(false);
        spawn(async move {
            let result = async {
                let client = app().lidarr()?;
                background(async move { client.monitor_and_search(id).await }).await
            };
            let result = result.await;
            let Some(this) = this.upgrade() else { return };
            this.buttons.set_sensitive(true);
            let sent = tr("Búsqueda automática enviada. Sigue el progreso en Descargas.");
            show_message(&this.message, &result.map_or_else(|error| error.to_string(), |()| sent.into()));
        });
    }

    fn interactive(self: &Rc<Self>, button: &gtk::Button) {
        if self.album.borrow().in_library() {
            self.open_interactive();
        } else {
            // Lidarr only searches releases of albums it tracks: add it first, without the automatic search.
            self.add(button, false);
        }
    }

    fn add(self: &Rc<Self>, button: &gtk::Button, search_now: bool) {
        let target = add::Target::Album(self.album.borrow().clone());
        add::present(button, target, search_now, glib::clone!(#[weak(rename_to = this)] self, move |added| {
            if let add::Target::Album(album) = added {
                this.album.replace(album);
            }
            this.show();
            if search_now {
                show_message(&this.message, tr("Enviado a Lidarr. Sigue el progreso en Descargas."));
            } else {
                this.open_interactive();
            }
        }));
    }

    fn open_interactive(&self) {
        let album = self.album.borrow();
        nav::open(&self.message, Route::InteractiveSearch(album.id, album.title.clone()));
    }
}
