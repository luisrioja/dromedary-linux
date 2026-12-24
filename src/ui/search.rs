//! Buscar: recent searches and genres, then results by kind.

use super::list::{self, MediaRow, SongList};
use super::loadable::{failure, loadable, spinner};
use super::nav::{self, Page, Route};
use super::{cards, column, grid, icon, no_results, not_configured, row, section_title, text, With};
use crate::api::subsonic::{Genre, SearchResult};
use crate::app::app;
use crate::core::background;
use crate::core::config::Service;
use crate::core::i18n::{tr, trf};
use adw::prelude::*;
use gtk::glib;
use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::time::Duration;

#[derive(Clone, Copy, Debug, Default, PartialEq)]
enum Scope {
    #[default]
    All,
    Artists,
    Albums,
    Songs,
}

struct Search {
    entry: gtk::SearchEntry,
    scopes: gtk::Box,
    bin: adw::Bin,
    scope: Cell<Scope>,
    result: RefCell<Option<Rc<SearchResult>>>,
    task: RefCell<Option<glib::JoinHandle<()>>>,
}

pub fn page() -> (Page, gtk::SearchEntry) {
    let entry = gtk::SearchEntry::builder().placeholder_text(tr("Artistas, álbumes, canciones…")).hexpand(true).build();
    let bin = adw::Bin::builder().vexpand(true).build();
    if !app().has(Service::Navidrome) {
        bin.set_child(Some(&not_configured("Navidrome")));
        return (Page::new(tr("Buscar"), &bin).with_root_buttons(), entry);
    }
    let scopes = row(6);
    scopes.set_visible(false);
    let bar = column(8).with(&entry).with(&scopes);
    bar.add_css_class("page-search");
    let content = column(0).with(&bar).with(&bin);
    let search = Rc::new(Search { entry: entry.clone(), scopes, bin, scope: Cell::default(), result: RefCell::default(), task: RefCell::default() });

    let mut first: Option<gtk::ToggleButton> = None;
    for (scope, label) in [(Scope::All, tr("Todo")), (Scope::Artists, tr("Artistas")), (Scope::Albums, tr("Álbumes")), (Scope::Songs, tr("Canciones"))] {
        let button = gtk::ToggleButton::builder().label(label).css_classes(["pill-toggle"]).active(scope == Scope::All).build();
        button.set_group(first.as_ref());
        first.get_or_insert_with(|| button.clone());
        button.connect_toggled(glib::clone!(#[weak] search, move |button| {
            if button.is_active() {
                search.scope.set(scope);
                search.show_results();
            }
        }));
        search.scopes.append(&button);
    }
    entry.connect_changed(glib::clone!(#[weak] search, move |_| search.query_changed()));
    entry.connect_activate(glib::clone!(#[weak] search, move |_| search.remember()));
    entry.connect_stop_search(|entry| entry.set_text(""));
    search.browse();

    let page = Page::new(tr("Buscar"), &content).with_root_buttons();
    // The page owns the search.
    let owner = RefCell::new(Some(search));
    content.connect_destroy(move |_| drop(owner.take()));
    (page, entry)
}

impl Search {
    fn query(&self) -> String {
        self.entry.text().trim().to_owned()
    }

    fn query_changed(self: &Rc<Self>) {
        if let Some(task) = self.task.take() {
            task.abort();
        }
        let query = self.query();
        self.scopes.set_visible(!query.is_empty());
        if query.is_empty() {
            self.result.take();
            return self.browse();
        }
        let this = Rc::downgrade(self);
        self.task.replace(Some(glib::spawn_future_local(async move {
            glib::timeout_future(Duration::from_millis(250)).await;
            let Ok(client) = app().subsonic() else { return };
            // Keep the previous results on screen while the next ones load; only the first search shows a spinner.
            if let Some(this) = this.upgrade().filter(|this| this.result.borrow().is_none()) {
                this.bin.set_child(Some(&spinner()));
            }
            let term = query.clone();
            let result = background(async move { client.search(&term).await }).await;
            let Some(this) = this.upgrade() else { return };
            match result {
                Ok(result) => {
                    this.result.replace(Some(Rc::new(result)));
                    this.show_results();
                }
                Err(error) => {
                    this.result.take();
                    let retry = glib::clone!(#[weak] this, move || this.query_changed());
                    this.bin.set_child(Some(&failure(&error.to_string(), retry)));
                }
            }
        })));
    }

    fn remember(&self) {
        let term = self.query();
        if term.is_empty() {
            return;
        }
        app().update_state(|state| {
            state.search_recents.retain(|recent| *recent != term);
            state.search_recents.insert(0, term);
            state.search_recents.truncate(10);
        });
    }

    // MARK: Without a query: recents and genres

    fn browse(self: &Rc<Self>) {
        let mut sections: Vec<gtk::Widget> = Vec::new();
        let recents = app().state.borrow().search_recents.clone();
        if !recents.is_empty() {
            let title = section_title(tr("Recientes"));
            title.set_hexpand(true);
            let clear = gtk::Button::builder().label(tr("Borrar")).css_classes(["flat", "accent"]).valign(gtk::Align::Center).build();
            let terms = column(0);
            for term in recents {
                let content = row(12).with(&icon("dromedary-search-symbolic", &["dim-label"])).with(&text(&term, &[]));
                terms.append(&list::clickable(&content, glib::clone!(#[weak(rename_to = this)] self, move |_| {
                    this.entry.set_text(&term);
                    this.entry.set_position(-1);
                })));
            }
            let section = column(8).with(&row(12).with(&title).with(&clear)).with(&terms);
            clear.connect_clicked(glib::clone!(#[weak] section, move |_| {
                app().update_state(|state| state.search_recents.clear());
                section.set_visible(false);
            }));
            sections.push(cards::margins(&section));
        }
        let genres = loadable(
            || async {
                let client = app().subsonic()?;
                background(async move { client.genres().await }).await
            },
            |genres: Vec<Genre>| {
                let tiles = genres.iter().take(40).enumerate().map(|(index, genre)| {
                    let label = text(&genre.value, &["tile-name"]);
                    label.set_valign(gtk::Align::End);
                    label.set_max_width_chars(1);
                    label.set_hexpand(true);
                    let tile = gtk::Button::builder().child(&label).css_classes(["tile", &color_class(index)]).build();
                    let name = genre.value.clone();
                    nav::link(&tile, move || Route::Genre(name.clone()));
                    tile
                });
                grid::adaptive(160, i32::MAX, 12, 12).with_all(tiles).upcast()
            },
        );
        sections.push(cards::margins(&column(12).with(&section_title(tr("Explorar categorías"))).with(&genres)));
        self.bin.set_child(Some(&cards::page(sections)));
    }

    // MARK: Results

    fn show_results(self: &Rc<Self>) {
        let Some(result) = self.result.borrow().clone() else { return };
        if result.artists.is_empty() && result.albums.is_empty() && result.songs.is_empty() {
            return self.bin.set_child(Some(&no_results(&self.query())));
        }
        let scope = self.scope.get();
        let shows = |kind| scope == Scope::All || scope == kind;
        let limit = |all: usize| if scope == Scope::All { all } else { 50 };
        let list = SongList::new(false);
        let link = |content: MediaRow, route: Route| {
            list::clickable(&content, glib::clone!(#[weak(rename_to = this)] self, move |button| {
                this.remember();
                nav::open(button, route.clone());
            }))
        };
        if shows(Scope::Artists) {
            for artist in result.artists.iter().take(limit(3)) {
                let content = MediaRow::new(48, f32::MAX, cards::MICROPHONE);
                content.set(&artist.name, tr("Artista"), app().cover_url(Some(artist.cover()), 120));
                list.push(&link(content.with_chevron(), Route::Artist(artist.id.clone())));
            }
        }
        if shows(Scope::Albums) {
            for album in result.albums.iter().take(limit(6)) {
                let content = MediaRow::new(48, 4.0, cards::NOTE);
                let subtitle = trf("Álbum · %@", &[&album.artist.as_deref().unwrap_or_default()]);
                content.set(&album.name, &subtitle, app().cover_url(Some(album.cover()), 120));
                list.push(&link(content.with_chevron(), Route::Album(album.id.clone())));
            }
        }
        if shows(Scope::Songs) {
            list.push_songs(result.songs.iter().cloned());
        }
        list.view.connect_activate(glib::clone!(#[weak(rename_to = this)] self, move |_, _| this.remember()));
        self.bin.set_child(Some(&list::scrolled(&list.view)));
    }
}

/// The eight colors of genre and station tiles, in turns. Defined in the stylesheet.
pub fn color_class(index: usize) -> String {
    format!("tile-{}", index % 8)
}
