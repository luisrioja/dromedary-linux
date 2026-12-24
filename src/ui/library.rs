//! Biblioteca and the lists it leads to.

use super::list::{self, List, MediaRow, SongList};
use super::loadable::loadable;
use super::nav::{self, Page, Route};
use super::{cards, column, detail, grid, icon, menu, play_shuffle_buttons, row, section_title, status_page, text, watch, With};
use crate::api::subsonic::{Album, AlbumList, Artist, Genre, Playlist, SearchResult};
use crate::app::{app, spawn};
use crate::core::config::Service;
use crate::core::i18n::{tr, trf, trn};
use crate::core::{background, format};
use adw::prelude::*;
use gtk::glib;
use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::rc::Rc;

pub fn page() -> Page {
    let links = column(0);
    links.add_css_class("page-margin");
    let albums = || Route::Albums(tr("Álbumes").into(), AlbumList::Alphabetical);
    let rows: [(&str, &str, fn() -> Route); 7] = [
        (tr("Playlists"), "dromedary-playlist-symbolic", || Route::Playlists),
        (tr("Artistas"), "dromedary-microphone-symbolic", || Route::Artists),
        (tr("Álbumes"), "dromedary-album-symbolic", albums),
        (tr("Canciones"), "dromedary-note-symbolic", || Route::Songs),
        (tr("Géneros"), "dromedary-guitar-symbolic", || Route::Genres),
        (tr("Favoritos"), "dromedary-star-symbolic", || Route::Favorites),
        (tr("Descargado"), "dromedary-download-symbolic", || Route::Downloads),
    ];
    for (title, name, route) in rows {
        let label = text(title, &["library-label"]);
        label.set_hexpand(true);
        let symbol = icon(name, &["accent"]);
        symbol.set_pixel_size(20);
        let content = row(16).with(&symbol).with(&label).with(&icon("dromedary-go-symbolic", &["chevron"]));
        links.append(&list::clickable(&content, move |button| nav::open(button, route())));
    }
    links.add_css_class("library-links");

    let mut sections: Vec<gtk::Widget> = vec![column(0).with(&pinned()).with(&links).upcast()];
    if app().has(Service::Navidrome) {
        let recent = loadable(
            || async {
                let client = app().subsonic()?;
                background(async move { client.albums(AlbumList::Newest, 24).await }).await
            },
            |albums: Vec<Album>| detail::small_album_grid(&albums).upcast(),
        );
        recent.set_size_request(-1, 200);
        sections.push(cards::margins(&column(12).with(&section_title(tr("Añadido recientemente"))).with(&recent)));
    }
    let content = cards::page(sections);
    content.add_css_class("library-page");
    Page::new(tr("Biblioteca"), &content).with_root_buttons()
}

/// Pinned playlists as large tiles, in the user's order.
fn pinned() -> gtk::Widget {
    let tiles = grid::adaptive(104, 180, 12, 14);
    tiles.add_css_class("page-margin");
    tiles.add_css_class("pinned");
    tiles.set_visible(false);
    let known: Rc<RefCell<HashMap<String, Playlist>>> = Rc::default();
    let show = {
        let known = known.clone();
        move |tiles: &gtk::Box| {
            while let Some(child) = tiles.first_child() {
                tiles.remove(&child);
            }
            let known = known.borrow();
            let pins = app().config.borrow().pinned_playlists.clone();
            for (index, playlist) in pins.iter().enumerate().filter_map(|(index, id)| known.get(id).map(|playlist| (index, playlist))) {
                tiles.append(&cards::pinned_playlist(playlist, index == 0, index + 1 == pins.len()));
            }
            tiles.set_visible(tiles.first_child().is_some());
        }
    };
    let load = move |tiles: &gtk::Box| {
        let Ok(client) = app().subsonic() else { return };
        if app().config.borrow().pinned_playlists.is_empty() {
            return show(tiles);
        }
        let (tiles, known, show) = (tiles.downgrade(), known.clone(), show.clone());
        spawn(async move {
            let Ok(playlists) = background(async move { client.playlists().await }).await else { return };
            let Some(tiles) = tiles.upgrade() else { return };
            known.replace(playlists.into_iter().map(|playlist| (playlist.id.clone(), playlist)).collect());
            app().prune_pins(|id| known.borrow().contains_key(id));
            show(&tiles);
        });
    };
    load(&tiles);
    watch(&app().bus, "pins", &tiles, load.clone());
    watch(&app().bus, "reload", &tiles, load);
    tiles.upcast()
}

// MARK: Artists

pub fn artists() -> Page {
    let content = loadable(
        || async {
            let client = app().subsonic()?;
            background(async move { client.artists().await }).await
        },
        |artists: Vec<Artist>| {
            let list = Rc::new(List::new(
                || MediaRow::new(48, f32::MAX, cards::MICROPHONE).with_chevron(),
                |row: &MediaRow, artist: &Artist| row.set(&artist.name, "", app().cover_url(Some(artist.cover()), 120)),
                |view, artist| nav::open(view, Route::Artist(artist.id.clone())),
            ));
            list.set(artists.iter().cloned());
            let filter = gtk::SearchEntry::builder().placeholder_text(tr("Buscar en artistas")).css_classes(["page-search"]).build();
            let scroller = list::scrolled(&list.view);
            filter.connect_search_changed(move |entry| {
                let query = entry.text().to_lowercase();
                list.set(artists.iter().filter(|artist| artist.name.to_lowercase().contains(&query)).cloned());
            });
            column(0).with(&filter).with(&scroller).upcast()
        },
    );
    Page::new(tr("Artistas"), &content)
}

// MARK: Songs

pub fn songs() -> Page {
    const PAGE: u32 = 200;
    let list = Rc::new(SongList::new(false));
    let header = play_shuffle_buttons(glib::clone!(#[weak] list, move |shuffled| list.play(shuffled)));
    header.add_css_class("list-buttons");
    list.push(&header);
    let scroller = list::scrolled(&list.view);
    let (loading, exhausted) = (Rc::new(Cell::new(false)), Rc::new(Cell::new(false)));
    let load = glib::clone!(#[strong] list, move || {
        let Ok(client) = app().subsonic() else { return };
        if exhausted.get() || loading.replace(true) {
            return;
        }
        let (list, loading, exhausted) = (Rc::downgrade(&list), loading.clone(), exhausted.clone());
        spawn(async move {
            let Some(offset) = list.upgrade().map(|list| list.songs().borrow().len()) else { return };
            let result = background(async move { client.all_songs(PAGE, offset).await }).await;
            loading.set(false);
            let Some(list) = list.upgrade() else { return };
            match result {
                Ok(songs) => {
                    exhausted.set(songs.len() < PAGE as usize);
                    list.push_songs(songs);
                }
                Err(error) => {
                    // Stop here instead of asking again at every scroll.
                    exhausted.set(true);
                    app().toast(&error.to_string());
                }
            }
        });
    });
    load();
    list.on_near_end(&scroller, load);
    Page::new(tr("Canciones"), &scroller)
}

// MARK: Playlists

pub fn playlists() -> Page {
    let content = loadable(
        || async {
            let client = app().subsonic()?;
            background(async move { client.playlists().await }).await
        },
        |playlists: Vec<Playlist>| {
            let list = List::new(
                playlist_row,
                |row: &MediaRow, playlist: &Playlist| {
                    row.set(&playlist.name, &cards::song_count(playlist.song_count), app().cover_url(Some(playlist.cover()), 160));
                    row.set_widget_name(&playlist.id);
                    show_pin(row);
                },
                |view, playlist| nav::open(view, Route::Playlist(playlist.id.clone())),
            );
            list.set(playlists);
            list::scrolled(&list.view).upcast()
        },
    );
    Page::new(tr("Playlists"), &content)
}

/// The widget name carries the playlist the recycled row is showing.
fn playlist_row() -> MediaRow {
    let row = MediaRow::new(56, 6.0, cards::PLAYLIST);
    let pin = gtk::Button::builder().icon_name("dromedary-pin-symbolic").css_classes(["flat", "circular", "pin"]).valign(gtk::Align::Center).build();
    pin.connect_clicked(glib::clone!(#[weak] row, move |_| app().toggle_pin(&row.widget_name())));
    row.trailing().append(&pin);
    menu::attach(&row, |row| vec![cards::pin_entry(&row.widget_name())]);
    watch(&app().bus, "pins", &row, show_pin);
    row.with_chevron()
}

fn show_pin(row: &MediaRow) {
    let pinned = app().is_pinned(&row.widget_name());
    if let Some(pin) = row.trailing().first_child() {
        pin.set_tooltip_text(Some(if pinned { tr("Dejar de fijar") } else { tr("Fijar en Biblioteca") }));
        if pinned { pin.add_css_class("accent") } else { pin.remove_css_class("accent") }
    }
}

// MARK: Genres

pub fn genres() -> Page {
    let content = loadable(
        || async {
            let client = app().subsonic()?;
            background(async move { client.genres().await }).await
        },
        |genres: Vec<Genre>| {
            let list = List::new(
                || {
                    let row = MediaRow::new(0, 0.0, cards::NOTE);
                    row.trailing().append(&text("", &["dim-label"]));
                    row.add_css_class("tall");
                    row.with_chevron()
                },
                |row: &MediaRow, genre: &Genre| {
                    row.set(&genre.value, "", None);
                    if let Some(count) = row.trailing().first_child().and_downcast::<gtk::Label>() {
                        count.set_label(&trn("%lld álbumes", i64::from(genre.album_count.unwrap_or(0)), &[]));
                    }
                },
                |view, genre| nav::open(view, Route::Genre(genre.value.clone())),
            );
            list.set(genres);
            list::scrolled(&list.view).upcast()
        },
    );
    Page::new(tr("Géneros"), &content)
}

// MARK: Favorites

pub fn favorites() -> Page {
    let content = loadable(
        || async {
            let client = app().subsonic()?;
            background(async move { client.starred().await }).await
        },
        |result: SearchResult| {
            if result.artists.is_empty() && result.albums.is_empty() && result.songs.is_empty() {
                return status_page("dromedary-star-symbolic", tr("Favoritos"), tr("Marca con una estrella lo que más te guste y aparecerá aquí.")).upcast();
            }
            // Shelves and songs share one virtualized list.
            let list = Rc::new(SongList::new(false));
            let shelves = column(24);
            shelves.add_css_class("list-shelves");
            let artists = cards::shelf(tr("Artistas"), None, result.artists.iter().map(cards::artist));
            let albums = cards::shelf(tr("Álbumes"), None, result.albums.iter().map(|album| cards::album(album, Some(170))));
            artists.into_iter().chain(albums).for_each(|shelf| shelves.append(&shelf));
            if !result.songs.is_empty() {
                let buttons = play_shuffle_buttons(glib::clone!(#[weak] list, move |shuffled| list.play(shuffled)));
                shelves.append(&cards::margins(&column(12).with(&section_title(tr("Canciones"))).with(&buttons)));
            }
            list.push(&shelves);
            list.push_songs(result.songs);
            keep(&list);
            list::scrolled(&list.view).upcast()
        },
    );
    Page::new(tr("Favoritos"), &content)
}

/// Ties a list's data to its widget: the header's buttons only hold it weakly.
fn keep(list: &Rc<SongList>) {
    let holder = RefCell::new(Some(list.clone()));
    list.view.connect_destroy(move |_| drop(holder.take()));
}

// MARK: Downloads

pub fn downloads() -> Page {
    let bin = adw::Bin::builder().vexpand(true).build();
    let bars: Rc<RefCell<HashMap<String, gtk::ProgressBar>>> = Rc::default();
    let build = {
        let bars = bars.clone();
        move |bin: &adw::Bin| {
            let downloads = &app().downloads;
            let songs = downloads.songs();
            bars.borrow_mut().clear();
            if songs.is_empty() && downloads.active_count() == 0 {
                let description = tr("Descarga álbumes o canciones para escucharlos sin conexión.");
                return bin.set_child(Some(&status_page("dromedary-download-symbolic", tr("Nada descargado"), description)));
            }
            let list = Rc::new(SongList::new(false));
            if downloads.active_count() > 0 {
                let section = column(12).with(&section_title(tr("Descargando")));
                downloads.for_each_active(|id, active| {
                    let bar = gtk::ProgressBar::builder().fraction(active.fraction).hexpand(true).valign(gtk::Align::Center).build();
                    let cancel = super::icon_button("dromedary-stop-symbolic", tr("Cancelar"));
                    let song = id.to_owned();
                    cancel.connect_clicked(move |_| app().downloads.remove(&song));
                    section.append(&column(2).with(&text(&active.title, &[])).with(&row(12).with(&bar).with(&cancel)));
                    bars.borrow_mut().insert(id.to_owned(), bar);
                });
                section.add_css_class("list-section");
                list.push(&section);
            }
            if !songs.is_empty() {
                let buttons = play_shuffle_buttons(glib::clone!(#[weak] list, move |shuffled| list.play(shuffled)));
                buttons.add_css_class("list-buttons");
                list.push(&buttons);
                list.push_songs(songs);
                list.push(&text(&trf("Ocupa %@", &[&format::byte_count(downloads.total_bytes())]), &["dim-label", "small", "list-footer"]));
            }
            keep(&list);
            // Keep the place in the list when a download ends or is deleted.
            let position = bin.child().and_downcast::<gtk::ScrolledWindow>().map_or(0.0, |scroller| scroller.vadjustment().value());
            let scroller = list::scrolled(&list.view);
            bin.set_child(Some(&scroller));
            if position > 0.0 {
                glib::idle_add_local_once(move || scroller.vadjustment().set_value(position));
            }
        }
    };
    build(&bin);
    watch(&app().downloads, "changed", &bin, build);
    watch(&app().downloads, "progress", &bin, move |_| {
        app().downloads.for_each_active(|id, active| {
            if let Some(bar) = bars.borrow().get(id) {
                bar.set_fraction(active.fraction);
            }
        });
    });
    Page::new(tr("Descargado"), &bin)
}
