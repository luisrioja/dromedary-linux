//! Inicio: featured albums and shelves. The last known contents show at once while the new ones load.

use super::loadable;
use super::nav::{Page, Route};
use super::{cards, grid, not_configured, watch};
use crate::api::subsonic::{Album, AlbumList, Playlist};
use crate::app::{app, spawn};
use crate::core::background;
use crate::core::config::{Service, paths, write_atomic};
use crate::core::http::Result;
use crate::core::i18n::tr;
use adw::prelude::*;
use serde::{Deserialize, Serialize};
use std::cell::RefCell;
use std::rc::Rc;

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
struct Content {
    /// Server and user these albums belong to.
    account: String,
    recent: Vec<Album>,
    newest: Vec<Album>,
    frequent: Vec<Album>,
    random: Vec<Album>,
    starred: Vec<Album>,
    playlists: Vec<Playlist>,
}

fn file() -> std::path::PathBuf {
    paths().cache.join("home.json")
}

async fn load() -> Result<Content> {
    let client = app().subsonic()?;
    background(async move {
        let list = |kind| client.albums(kind, 20);
        let (recent, newest, frequent, random, starred, playlists) = tokio::join!(
            list(AlbumList::Recent),
            list(AlbumList::Newest),
            list(AlbumList::Frequent),
            list(AlbumList::Random),
            list(AlbumList::Starred),
            client.playlists()
        );
        Ok(Content {
            account: client.account(),
            recent: recent?,
            newest: newest?,
            frequent: frequent?,
            random: random?,
            starred: starred.unwrap_or_default(),
            playlists: playlists.unwrap_or_default(),
        })
    })
    .await
}

pub fn page() -> Page {
    let bin = adw::Bin::builder().vexpand(true).build();
    if app().has(Service::Navidrome) {
        let shown: Rc<RefCell<Option<Content>>> = Rc::default();
        let account = app().subsonic().map(|client| client.account()).unwrap_or_default();
        let cached = std::fs::read(file()).ok().and_then(|data| serde_json::from_slice::<Content>(&data).ok());
        if let Some(content) = cached.filter(|content| content.account == account) {
            bin.set_child(Some(&build(&content)));
            shown.replace(Some(content));
        } else {
            bin.set_child(Some(&loadable::spinner()));
        }
        refresh(&bin, shown.clone(), false);
        watch(&app().bus, "reload", &bin, move |bin| {
            if bin.is_mapped() {
                refresh(bin, shown.clone(), true);
            }
        });
    } else {
        bin.set_child(Some(&not_configured("Navidrome")));
    }
    Page::new(tr("Inicio"), &bin).with_root_buttons()
}

/// `shuffle` also replaces the random albums; otherwise they stay, so that the screen doesn't change under the pointer.
fn refresh(bin: &adw::Bin, shown: Rc<RefCell<Option<Content>>>, shuffle: bool) {
    let bin = bin.downgrade();
    spawn(async move {
        let result = load().await;
        let Some(bin) = bin.upgrade() else { return };
        match result {
            Ok(mut content) => {
                if let Ok(json) = serde_json::to_vec(&content) {
                    crate::core::RUNTIME.spawn_blocking(move || write_atomic(&file(), &json, false));
                }
                if let Some(previous) = &*shown.borrow()
                    && !shuffle
                    && !previous.random.is_empty()
                {
                    content.random.clone_from(&previous.random);
                }
                if shown.borrow().as_ref() != Some(&content) {
                    bin.set_child(Some(&build(&content)));
                    shown.replace(Some(content));
                }
            }
            // Offline: whatever was on screen is still useful.
            Err(error) if shown.borrow().is_some() => app().toast(&error.to_string()),
            Err(error) => {
                let retry = glib::clone!(#[weak] bin, #[strong] shown, move || {
                    bin.set_child(Some(&loadable::spinner()));
                    refresh(&bin, shown.clone(), false);
                });
                bin.set_child(Some(&loadable::failure(&error.to_string(), retry)));
            }
        }
    });
}

use gtk::glib;

fn build(content: &Content) -> gtk::Widget {
    let featured = if content.recent.is_empty() { &content.newest } else { &content.recent };
    let heroes = grid::single_row(240, 380, 16);
    featured.iter().take(3).for_each(|album| heroes.append(&cards::hero(album)));

    let albums = |albums: &[Album]| albums.iter().map(|album| cards::album(album, Some(170))).collect::<Vec<_>>();
    let link = |title: &str, list| Some(Route::Albums(title.to_owned(), list));
    let shelves = [
        cards::shelf(tr("Escuchado recientemente"), link(tr("Escuchado recientemente"), AlbumList::Recent), albums(content.recent.get(3..).unwrap_or_default())),
        cards::shelf(tr("Tus playlists"), Some(Route::Playlists), content.playlists.iter().map(cards::playlist)),
        cards::shelf(tr("Añadido recientemente"), link(tr("Añadido recientemente"), AlbumList::Newest), albums(&content.newest)),
        cards::shelf(tr("Lo más escuchado"), link(tr("Lo más escuchado"), AlbumList::Frequent), albums(&content.frequent)),
        cards::shelf(tr("Favoritos"), Some(Route::Favorites), albums(&content.starred)),
        cards::shelf(tr("Descubre"), None, albums(&content.random)),
    ];
    let heroes = (!featured.is_empty()).then(|| cards::margins(&heroes));
    cards::page(heroes.into_iter().chain(shelves.into_iter().flatten().map(Cast::upcast)))
}
