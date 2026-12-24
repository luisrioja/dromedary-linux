//! Novedades: search Lidarr's metadata, send albums and artists to the server and follow the downloads.

mod add;
mod album;
mod queue;
mod releases;

pub use album::{album, artist};
pub use releases::interactive_search;

use super::list::{self, MediaRow};
use super::loadable::{loadable, spinner};
use super::nav::{self, Page, Route};
use super::{cards, column, icon, no_results, not_configured, paragraph, section_title, status_page, text, With};
use crate::api::lidarr::{self as api, Album};
use crate::app::app;
use crate::core::config::Service;
use crate::core::i18n::tr;
use crate::core::{background, format};
use adw::prelude::*;
use gtk::glib;
use std::cell::RefCell;
use std::collections::HashSet;
use std::rc::Rc;
use std::time::Duration;

/// Builds the page and the function that switches between discovering and downloads.
pub fn page() -> (Page, Rc<dyn Fn(usize)>) {
    if !app().has(Service::Lidarr) {
        return (Page::new(tr("Novedades"), &not_configured("Lidarr")).with_root_buttons(), Rc::new(|_| {}));
    }
    let entry = gtk::SearchEntry::builder().placeholder_text(tr("Buscar artistas o álbumes para descargar")).css_classes(["page-search"]).build();
    let (panes, switcher, select) = super::radio::panes([(tr("Descubrir"), discover as fn() -> gtk::Widget), (tr("Descargas"), queue::pane)]);
    let results = adw::Bin::builder().vexpand(true).build();
    let browse = column(0).with(&switcher).with(&panes);
    let stack = gtk::Stack::builder().vexpand(true).build();
    stack.add_child(&browse);
    stack.add_child(&results);

    let task: Rc<RefCell<Option<glib::JoinHandle<()>>>> = Rc::default();
    entry.connect_changed(glib::clone!(#[weak] stack, #[weak] browse, #[weak] results, move |entry| {
        if let Some(task) = task.take() {
            task.abort();
        }
        let query = entry.text().trim().to_owned();
        if query.is_empty() {
            stack.set_visible_child(&browse);
            return;
        }
        stack.set_visible_child(&results);
        results.set_child(Some(&spinner()));
        if query.chars().count() < 2 {
            return;
        }
        let results = results.downgrade();
        task.replace(Some(glib::spawn_future_local(async move {
            glib::timeout_future(Duration::from_millis(450)).await;
            let Ok(client) = app().lidarr() else { return };
            let term = query.clone();
            let found = background(async move { client.search(&term).await }).await;
            let Some(results) = results.upgrade() else { return };
            results.set_child(Some(&match found {
                Ok(items) => search_results(&query, items),
                Err(error) => status_page("dromedary-warning-symbolic", tr("Error de búsqueda"), &error.to_string()).upcast(),
            }));
        })));
    }));
    entry.connect_stop_search(|entry| entry.set_text(""));
    let clear = glib::clone!(#[weak] entry, move |index: usize| {
        entry.set_text("");
        select(index);
    });
    let content = column(0).with(&entry).with(&stack);
    (Page::new(tr("Novedades"), &content).with_root_buttons(), Rc::new(clear))
}

fn search_results(query: &str, items: Vec<api::SearchItem>) -> gtk::Widget {
    let (mut artists, mut albums) = (Vec::new(), Vec::new());
    for item in items {
        artists.extend(item.artist);
        albums.extend(item.album);
    }
    if artists.is_empty() && albums.is_empty() {
        return no_results(query);
    }
    let mut sections: Vec<gtk::Widget> = Vec::new();
    sections.extend(cards::shelf(tr("Artistas"), None, artists.iter().map(cards::lidarr_artist)).map(Cast::upcast));
    if !albums.is_empty() {
        let rows = column(0).with_all(albums.iter().map(album_row));
        sections.push(cards::margins(&column(8).with(&section_title(tr("Álbumes, sencillos y EP"))).with(&rows)));
    }
    let note = tr("Lidarr gestiona la música por álbumes: para una canción suelta, descarga el sencillo o el álbum que la contiene.");
    sections.push(cards::margins(&paragraph(note, &["dim-label", "small"], -1)));
    cards::page(sections)
}

// MARK: Discover

fn discover() -> gtk::Widget {
    loadable(
        || async {
            let client = app().lidarr()?;
            background(async move {
                let (queue, history, missing) = tokio::join!(client.queue(10), client.history(60), client.missing(20));
                let mut seen = HashSet::new();
                let imported: Vec<Album> = history?
                    .into_iter()
                    .filter(|item| matches!(item.event_type.as_deref(), Some("downloadImported" | "trackFileImported")))
                    .filter_map(|item| item.album)
                    .filter(|album| !album.foreign_album_id.is_empty() && seen.insert(album.foreign_album_id.clone()))
                    .collect();
                Ok((queue?, imported, missing.unwrap_or_default()))
            })
            .await
        },
        |(queue, imported, missing): (Vec<api::QueueItem>, Vec<Album>, Vec<Album>)| {
            if queue.is_empty() && imported.is_empty() && missing.is_empty() {
                let description = tr("Encuentra artistas y álbumes y envíalos a tu servidor con Lidarr.");
                return status_page("dromedary-search-symbolic", tr("Busca música nueva"), description).upcast();
            }
            let mut sections: Vec<gtk::Widget> = Vec::new();
            if !queue.is_empty() {
                let rows = queue.iter().take(3).map(|item| {
                    let row = queue::QueueRow::new();
                    row.show(item);
                    row.widget
                });
                let section = column(10).with(&section_title(tr("Descargando ahora"))).with_all(rows);
                sections.push(cards::margins(&section));
            }
            let shelf = |title, albums: &[Album]| cards::shelf(title, None, albums.iter().map(cards::lidarr_album));
            let shelves = [shelf(tr("Importado recientemente"), &imported), shelf(tr("Pendientes de descargar"), &missing)];
            sections.extend(shelves.into_iter().flatten().map(Cast::upcast));
            cards::page(sections)
        },
    )
    .upcast()
}

// MARK: Shared pieces

fn joined(parts: impl IntoIterator<Item = Option<String>>) -> String {
    parts.into_iter().flatten().filter(|part| !part.is_empty()).collect::<Vec<_>>().join(" · ")
}

fn quality_badge(name: &str) -> gtk::Label {
    let lower = name.to_lowercase();
    let has = |words: &[&str]| words.iter().any(|word| lower.contains(word));
    let color = if has(&["flac", "alac", "wav"]) {
        "lossless"
    } else if has(&["320", "v0"]) {
        "high"
    } else {
        "low"
    };
    let badge = text(name, &["quality", color]);
    badge.set_valign(gtk::Align::Center);
    badge
}

fn status_icon(album: &Album) -> Option<gtk::Image> {
    let (name, class) = if album.downloaded() {
        ("dromedary-check-circle-symbolic", "success")
    } else if album.in_library() && album.monitored {
        ("dromedary-clock-symbolic", "warning")
    } else if album.in_library() {
        ("dromedary-bookmark-symbolic", "dim-label")
    } else {
        return None;
    };
    Some(icon(name, &[class]))
}

fn album_row(album: &Album) -> gtk::Button {
    let row = MediaRow::new(56, 6.0, cards::NOTE);
    let details = joined([Some(album.artist_name().to_owned()), album.album_type.clone(), album.release_date.0.map(format::year)]);
    row.set(&album.title, &details, cards::lidarr_cover(album));
    if let Some(status) = status_icon(album) {
        row.trailing().append(&status);
    }
    let album = album.clone();
    list::clickable(&row.with_chevron(), move |button| nav::open(button, Route::LidarrAlbum(Box::new(album.clone()))))
}
