//! Covers with a caption, and the shelves they sit on.

use super::artwork::{self, Artwork, Shape};
use super::nav::{self, Route};
use super::{attempt, column, icon, menu, paragraph, row, section_title, text, With};
use crate::api::lidarr;
use crate::api::subsonic::{Album, Artist, Playlist, Song};
use crate::app::app;
use crate::core::background;
use crate::core::i18n::{tr, trn};
use adw::prelude::*;
use gtk::glib;
use std::rc::Rc;

pub const NOTE: &str = "dromedary-note-symbolic";
pub const MICROPHONE: &str = "dromedary-microphone-symbolic";
pub const PLAYLIST: &str = "dromedary-playlist-symbolic";

/// `Some(width)` on shelves; `None` in grids, where the cell decides.
fn cover(width: Option<i32>, radius: f32, placeholder: &'static str) -> Artwork {
    Artwork::new(width.map_or(Shape::Square, Shape::Fixed), radius, placeholder)
}

fn card(width: Option<i32>, content: &gtk::Box, route: Route) -> gtk::Button {
    let button = gtk::Button::builder().child(content).css_classes(["card-button"]).valign(gtk::Align::Start).build();
    if let Some(width) = width {
        button.set_size_request(width, -1);
        button.set_hexpand(false);
    }
    nav::link(&button, move || route.clone());
    button
}

fn caption(content: &str, dim: bool) -> gtk::Label {
    let label = text(content, if dim { &["caption-text", "dim-label"] } else { &["caption-text"] });
    // Without this the longest title would decide the width of the card.
    label.set_max_width_chars(1);
    label.set_hexpand(true);
    label
}

// MARK: Albums

pub fn album(album: &Album, width: Option<i32>) -> gtk::Button {
    let content = column(4)
        .with(&cover(width, 8.0, NOTE).with_url(app().cover_url(Some(album.cover()), 400)))
        .with(&caption(&album.name, false))
        .with(&caption(album.artist.as_deref().unwrap_or_default(), true));
    let button = card(width, &content, Route::Album(album.id.clone()));
    let id = album.id.clone();
    menu::attach(&button, move |_| album_menu(&id));
    button
}

/// Actions shared by album cards and the album page.
pub fn album_menu(id: &str) -> Vec<menu::Entry> {
    let with_songs = |action: fn(Vec<Song>)| {
        let id = id.to_owned();
        move || {
            let id = id.clone();
            attempt(async move {
                let client = app().subsonic()?;
                action(background(async move { client.album(&id).await }).await?.songs);
                Ok(())
            });
        }
    };
    let id = id.to_owned();
    vec![
        menu::action(tr("Reproducir"), "dromedary-play-symbolic", with_songs(|songs| app().play(&songs, 0, false))),
        menu::action(tr("Aleatorio"), "dromedary-shuffle-symbolic", with_songs(|songs| app().play(&songs, 0, true))),
        menu::Entry::Separator,
        menu::action(tr("Reproducir a continuación"), "dromedary-queue-symbolic", with_songs(|songs| app().play_next(&songs))),
        menu::action(tr("Reproducir después"), "dromedary-playlist-symbolic", with_songs(|songs| app().play_later(&songs))),
        menu::Entry::Separator,
        menu::action(tr("Me encanta"), "dromedary-star-symbolic", move || app().star_album(id.clone())),
        menu::action(tr("Descargar"), "dromedary-download-symbolic", with_songs(|songs| app().downloads.download(&songs))),
    ]
}

/// Large featured card at the top of Inicio.
pub fn hero(album: &Album) -> gtk::Button {
    let artwork = Artwork::new(Shape::Square, 14.0, NOTE).with_url(app().cover_url(Some(album.cover()), 1000));
    let texts = column(2)
        .with(&text(tr("ESCUCHADO RECIENTEMENTE"), &["hero-label"]))
        .with(&paragraph(&album.name, &["hero-title"], 2))
        .with(&text(album.artist.as_deref().unwrap_or_default(), &["hero-artist"]));
    texts.set_valign(gtk::Align::End);
    let shade = column(0).with(&texts);
    texts.set_vexpand(true);
    shade.add_css_class("hero-shade");
    let overlay = gtk::Overlay::builder().child(&artwork).build();
    overlay.add_overlay(&shade);
    let button = card(None, &column(0).with(&overlay), Route::Album(album.id.clone()));
    let id = album.id.clone();
    menu::attach(&button, move |_| album_menu(&id));
    button
}

/// A virtualized grid, for whole libraries.
pub fn album_grid(albums: Vec<Album>) -> gtk::Widget {
    let store = gtk::gio::ListStore::new::<glib::BoxedAnyObject>();
    store.extend_from_slice(&albums.into_iter().map(glib::BoxedAnyObject::new).collect::<Vec<_>>());
    let factory = gtk::SignalListItemFactory::new();
    factory.connect_bind(|_, item| {
        let item = item.downcast_ref::<gtk::ListItem>().expect("list item");
        if let Some(object) = item.item().and_downcast::<glib::BoxedAnyObject>() {
            let card = album(&object.borrow::<Album>(), None);
            card.set_size_request(150, -1);
            item.set_child(Some(&card));
            item.set_focusable(false);
        }
    });
    factory.connect_unbind(|_, item| {
        item.downcast_ref::<gtk::ListItem>().expect("list item").set_child(gtk::Widget::NONE);
    });
    let view = gtk::GridView::new(Some(gtk::NoSelection::new(Some(store))), Some(factory));
    view.set_max_columns(24);
    view.set_min_columns(2);
    view.add_css_class("album-grid");
    let scroller = artwork::scroller(&view, false);
    scroller.set_vexpand(true);
    scroller.upcast()
}

// MARK: Artists and playlists

pub fn artist(artist: &Artist) -> gtk::Button {
    let name = super::centered(caption(&artist.name, false));
    let content = column(6)
        .with(&cover(Some(130), f32::MAX, MICROPHONE).with_url(app().cover_url(Some(artist.cover()), 400)))
        .with(&name);
    card(Some(130), &content, Route::Artist(artist.id.clone()))
}

pub fn song_count(count: Option<u32>) -> String {
    trn("%lld canciones", i64::from(count.unwrap_or(0)), &[])
}

pub fn playlist(playlist: &Playlist) -> gtk::Button {
    let content = column(4)
        .with(&cover(Some(170), 8.0, PLAYLIST).with_url(app().cover_url(Some(playlist.cover()), 400)))
        .with(&caption(&playlist.name, false))
        .with(&caption(&song_count(playlist.song_count), true));
    let button = card(Some(170), &content, Route::Playlist(playlist.id.clone()));
    let id = playlist.id.clone();
    menu::attach(&button, move |_| vec![pin_entry(&id)]);
    button
}

pub fn pin_entry(id: &str) -> menu::Entry {
    let title = if app().is_pinned(id) { tr("Dejar de fijar") } else { tr("Fijar en Biblioteca") };
    let id = id.to_owned();
    menu::action(title, "dromedary-pin-symbolic", move || app().toggle_pin(&id))
}

/// A playlist pinned to the top of Biblioteca.
pub fn pinned_playlist(playlist: &Playlist, first: bool, last: bool) -> gtk::Button {
    let name = caption(&playlist.name, false);
    name.add_css_class("tile-title");
    let content = column(4)
        .with(&cover(None, 8.0, PLAYLIST).with_url(app().cover_url(Some(playlist.cover()), 400)))
        .with(&name);
    let button = card(None, &content, Route::Playlist(playlist.id.clone()));
    let id = playlist.id.clone();
    menu::attach(&button, move |_| {
        let play = |shuffled: bool| {
            let id = id.clone();
            move || play_playlist(id.clone(), shuffled)
        };
        let shift = |offset: isize| {
            let id = id.clone();
            move || app().move_pin(&id, offset)
        };
        let mut entries = vec![
            menu::action(tr("Reproducir"), "dromedary-play-symbolic", play(false)),
            menu::action(tr("Aleatorio"), "dromedary-shuffle-symbolic", play(true)),
            menu::Entry::Separator,
        ];
        if !first {
            entries.push(menu::action(tr("Mover antes"), "dromedary-up-symbolic", shift(-1)));
        }
        if !last {
            entries.push(menu::action(tr("Mover después"), "dromedary-down-symbolic", shift(1)));
        }
        entries.push(pin_entry(&id));
        entries
    });
    button
}

fn play_playlist(id: String, shuffled: bool) {
    attempt(async move {
        let client = app().subsonic()?;
        let playlist = background(async move { client.playlist(&id).await }).await?;
        app().play(&playlist.songs, 0, shuffled);
        Ok(())
    });
}

// MARK: Lidarr

fn lidarr_image(images: &[lidarr::Image], kind: &str) -> Option<String> {
    app().lidarr().ok()?.image_url(images, kind)
}

pub fn lidarr_cover(album: &lidarr::Album) -> Option<String> {
    lidarr_image(&album.images, "cover")
}

pub fn lidarr_poster(artist: &lidarr::Artist) -> Option<String> {
    lidarr_image(&artist.images, "poster")
}

pub fn lidarr_album(album: &lidarr::Album) -> gtk::Button {
    let content = column(4)
        .with(&cover(Some(160), 8.0, NOTE).with_url(lidarr_cover(album)))
        .with(&caption(&album.title, false))
        .with(&caption(album.artist_name(), true));
    card(Some(160), &content, Route::LidarrAlbum(Box::new(album.clone())))
}

pub fn lidarr_artist(artist: &lidarr::Artist) -> gtk::Button {
    let artwork = cover(Some(110), f32::MAX, MICROPHONE).with_url(lidarr_poster(artist));
    artwork.set_halign(gtk::Align::Center);
    let content = column(4).with(&artwork).with(&super::centered(caption(&artist.artist_name, false)));
    let note = if artist.in_library() { tr("En Lidarr") } else { artist.disambiguation.as_deref().unwrap_or_default() };
    if !note.is_empty() {
        let note = super::centered(caption(note, !artist.in_library()));
        note.add_css_class("tiny");
        if artist.in_library() {
            note.add_css_class("success");
        }
        content.append(&note);
    }
    card(Some(120), &content, Route::LidarrArtist(Box::new(artist.clone())))
}

// MARK: Shelves

/// A horizontal carousel with a title, which links somewhere when there's more to see.
pub fn shelf<W: IsA<gtk::Widget>>(title: &str, route: Option<Route>, cards: impl IntoIterator<Item = W>) -> Option<gtk::Box> {
    let content = row(14).with_all(cards);
    content.first_child()?;
    content.add_css_class("shelf");
    let heading: gtk::Widget = match route {
        Some(route) => {
            let button = gtk::Button::builder()
                .child(&row(4).with(&section_title(title)).with(&icon("dromedary-go-symbolic", &["chevron"])))
                .css_classes(["shelf-title"])
                .halign(gtk::Align::Start)
                .build();
            nav::link(&button, move || route.clone());
            button.upcast()
        }
        None => section_title(title).upcast(),
    };
    heading.set_hexpand(true);
    let scroller = artwork::scroller(&content, true);
    let arrows = arrows(&scroller);
    let header = row(8).with(&heading).with(&arrows);
    header.add_css_class("page-margin");
    Some(column(10).with(&header).with(&scroller))
}

/// Previous and next buttons, for those without a touchpad. Hidden when everything fits.
fn arrows(scroller: &gtk::ScrolledWindow) -> gtk::Box {
    let adjustment = scroller.hadjustment();
    let buttons = row(4);
    buttons.set_valign(gtk::Align::Center);
    let animation: Rc<std::cell::RefCell<Option<adw::TimedAnimation>>> = Rc::default();
    let mut arrows = Vec::new();
    for (name, tooltip, direction) in [("dromedary-go-symbolic", tr("Anterior"), -1.0), ("dromedary-go-symbolic", tr("Siguiente"), 1.0)] {
        let button = super::icon_button(name, tooltip);
        button.add_css_class("arrow");
        if direction < 0.0 {
            button.add_css_class("backward");
        }
        let animation = animation.clone();
        button.connect_clicked(glib::clone!(
            #[weak] adjustment,
            move |button| {
                let target = adjustment.value() + direction * (adjustment.page_size() * 0.8);
                let target = target.clamp(0.0, (adjustment.upper() - adjustment.page_size()).max(0.0));
                let property = adw::PropertyAnimationTarget::new(&adjustment, "value");
                let scroll = adw::TimedAnimation::new(button, adjustment.value(), target, 350, property);
                scroll.play();
                animation.replace(Some(scroll));
            }
        ));
        buttons.append(&button);
        arrows.push(button);
    }
    let update = glib::clone!(
        #[weak] buttons,
        move |adjustment: &gtk::Adjustment| {
            let end = adjustment.upper() - adjustment.page_size();
            // Visible or not, it keeps its room, so the title doesn't move.
            buttons.set_opacity(if end > 1.0 { 1.0 } else { 0.0 });
            arrows[0].set_sensitive(adjustment.value() > 1.0);
            arrows[1].set_sensitive(adjustment.value() < end - 1.0);
        }
    );
    adjustment.connect_changed(update.clone());
    adjustment.connect_value_changed(update);
    buttons
}

/// A vertical page of shelves and other sections.
pub fn page(sections: impl IntoIterator<Item = gtk::Widget>) -> gtk::Widget {
    let content = column(30).with_all(sections);
    content.add_css_class("page");
    let scroller = artwork::scroller(&content, false);
    scroller.set_vexpand(true);
    scroller.upcast()
}

/// Horizontal page margins for anything that isn't a shelf.
pub fn margins(child: &impl IsA<gtk::Widget>) -> gtk::Widget {
    child.add_css_class("page-margin");
    child.clone().upcast()
}
