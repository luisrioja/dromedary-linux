//! Album, artist, playlist and genre pages.

use super::artwork::{Artwork, Shape};
use super::list::SongList;
use super::loadable::loadable;
use super::nav::{self, Page, Route};
use super::song_row::SongRow;
use super::{attempt, cards, centered, column, grid, menu, paragraph, play_shuffle_buttons, row, section_title, text, With};
use crate::api::subsonic::{Album, AlbumList, Artist, Playlist, Song};
use crate::app::app;
use crate::core::i18n::{tr, trf, trn};
use crate::core::{background, format};
use adw::prelude::*;
use gtk::glib;
use std::cell::RefCell;
use std::rc::Rc;

/// The big centered cover at the top of albums, playlists and podcasts.
pub fn big_cover(size: i32, placeholder: &'static str, url: Option<String>) -> Artwork {
    let artwork = Artwork::new(Shape::Fixed(size), 10.0, placeholder).with_shadow().with_url(url);
    artwork.set_halign(gtk::Align::Center);
    artwork.set_margin_bottom(10);
    artwork
}

/// Text that opens a page, in the accent color.
pub fn text_link(label: &str, route: Option<Route>) -> gtk::Widget {
    let label = text(label, &["accent", "subheading"]);
    match route {
        Some(route) => {
            let button = gtk::Button::builder().child(&label).css_classes(["text-link"]).halign(gtk::Align::Center).build();
            nav::link(&button, move || route.clone());
            button.upcast()
        }
        None => centered(label).upcast(),
    }
}

fn joined<'a>(parts: impl IntoIterator<Item = Option<&'a str>>) -> String {
    parts.into_iter().flatten().filter(|part| !part.is_empty()).collect::<Vec<_>>().join(" · ")
}

fn total(count: usize, seconds: Option<u32>) -> String {
    trn("%lld canciones, %@", count as i64, &[&format::playback_time(f64::from(seconds.unwrap_or(0)))])
}

// MARK: Album

pub fn album(id: String) -> Page {
    let more: Rc<RefCell<Option<gtk::Button>>> = Rc::default();
    let content = loadable(
        {
            let id = id.clone();
            move || {
                let id = id.clone();
                async move {
                    let client = app().subsonic()?;
                    background(async move { client.album(&id).await }).await
                }
            }
        },
        glib::clone!(#[strong] more, move |album: Album| {
            if let Some(button) = &*more.borrow() {
                nav::set_title(button, &album.name);
            }
            album_content(album)
        }),
    );
    let page = Page::new("", &content);
    let button = menu::button(move |_| cards::album_menu(&id));
    page.header.pack_end(&button);
    more.replace(Some(button));
    page
}

fn album_content(album: Album) -> gtk::Widget {
    let list = Rc::new(SongList::new(true));
    let year = album.year.map(|year| year.to_string());
    let header = column(6)
        .with(&big_cover(280, cards::NOTE, app().cover_url(Some(album.cover()), 800)))
        .with(&centered(paragraph(&album.name, &["title-text"], 3)))
        .with(&text_link(album.artist.as_deref().unwrap_or_default(), album.artist_id.clone().map(Route::Artist)))
        .with(&centered(text(&joined([album.genre.as_deref(), year.as_deref()]), &["details"])))
        .with(&buttons(&list));
    header.add_css_class("detail-header");
    list.push(&header);

    let mut discs: Vec<u32> = album.songs.iter().map(|song| song.disc_number.unwrap_or(1)).collect();
    discs.sort_unstable();
    discs.dedup();
    for disc in &discs {
        if discs.len() > 1 {
            list.push(&text(&trf("Disco %lld", &[disc]), &["disc-title"]));
        }
        list.push_songs(album.songs.iter().filter(|song| song.disc_number.unwrap_or(1) == *disc).cloned());
    }

    let footer = column(2);
    footer.add_css_class("list-footer");
    if let Some(created) = album.created.0 {
        footer.append(&text(&format::long_date(created), &["dim-label", "small"]));
    }
    footer.append(&text(&total(album.songs.len(), album.duration), &["dim-label", "small"]));
    list.push(&footer);
    super::list::scrolled(&list.view).upcast()
}

/// Play and shuffle for everything in the list.
fn buttons(list: &Rc<SongList>) -> gtk::Box {
    let songs = list.songs();
    let buttons = play_shuffle_buttons(move |shuffled| app().play(songs.borrow().iter(), 0, shuffled));
    buttons.set_margin_top(10);
    buttons
}

// MARK: Playlist

pub fn playlist(id: String) -> Page {
    let songs: Rc<RefCell<Vec<Song>>> = Rc::default();
    let more: Rc<RefCell<Option<gtk::Button>>> = Rc::default();
    let content = loadable(
        {
            let id = id.clone();
            move || {
                let id = id.clone();
                async move {
                    let client = app().subsonic()?;
                    background(async move { client.playlist(&id).await }).await
                }
            }
        },
        glib::clone!(#[strong] songs, #[strong] more, move |playlist: Playlist| {
            songs.replace(playlist.songs.clone());
            if let Some(button) = &*more.borrow() {
                nav::set_title(button, &playlist.name);
            }
            playlist_content(playlist)
        }),
    );
    let page = Page::new("", &content);
    let button = menu::button(move |_| {
        let with_songs = |action: fn(&[Song])| {
            let songs = songs.clone();
            move || action(&songs.borrow())
        };
        vec![
            menu::action(tr("Aleatorio"), "dromedary-shuffle-symbolic", with_songs(|songs| app().play(songs, 0, true))),
            menu::action(tr("Reproducir después"), "dromedary-playlist-symbolic", with_songs(|songs| app().play_later(songs))),
            menu::action(tr("Descargar"), "dromedary-download-symbolic", with_songs(|songs| app().downloads.download(songs))),
            menu::Entry::Separator,
            cards::pin_entry(&id),
        ]
    });
    page.header.pack_end(&button);
    more.replace(Some(button));
    page
}

fn playlist_content(playlist: Playlist) -> gtk::Widget {
    let list = Rc::new(SongList::new(false));
    let header = column(6)
        .with(&big_cover(260, cards::PLAYLIST, app().cover_url(Some(playlist.cover()), 800)))
        .with(&centered(paragraph(&playlist.name, &["title-text"], 3)));
    if let Some(owner) = &playlist.owner {
        header.append(&text_link(owner, None));
    }
    if let Some(comment) = playlist.comment.as_deref().filter(|comment| !comment.is_empty()) {
        header.append(&centered(paragraph(comment, &["dim-label", "small"], 6)));
    }
    header.append(&buttons(&list));
    header.add_css_class("detail-header");
    list.push(&header);
    let count = playlist.songs.len();
    list.push_songs(playlist.songs);
    let footer = text(&total(count, playlist.duration), &["dim-label", "small", "list-footer"]);
    list.push(&footer);
    super::list::scrolled(&list.view).upcast()
}

// MARK: Artist

pub fn artist(id: String) -> Page {
    let anchor: Rc<RefCell<Option<glib::WeakRef<adw::HeaderBar>>>> = Rc::default();
    let content = loadable(
        move || {
            let id = id.clone();
            async move {
                let client = app().subsonic()?;
                background(async move {
                    let artist = client.artist(&id).await?;
                    let top = client.top_songs(&artist.name, 20).await.unwrap_or_default();
                    Ok((artist, top))
                })
                .await
            }
        },
        glib::clone!(#[strong] anchor, move |(artist, top): (Artist, Vec<Song>)| {
            if let Some(header) = anchor.borrow().as_ref().and_then(glib::WeakRef::upgrade) {
                nav::set_title(&header, &artist.name);
            }
            artist_content(artist, top)
        }),
    );
    let page = Page::new("", &content);
    anchor.replace(Some(page.header.downgrade()));
    page
}

fn artist_content(artist: Artist, top: Vec<Song>) -> gtk::Widget {
    let mut sections: Vec<gtk::Widget> = vec![artist_hero(&artist)];
    if !top.is_empty() {
        let list = gtk::ListBox::builder().selection_mode(gtk::SelectionMode::None).css_classes(["song-box"]).build();
        for song in top.iter().take(5) {
            let row = SongRow::new(false);
            row.set_song(song);
            list.append(&row);
        }
        list.connect_row_activated(move |_, row| app().play(&top, row.index().max(0) as usize, false));
        sections.push(cards::margins(&column(8).with(&section_title(tr("Canciones top"))).with(&list)));
    }
    let mut albums = artist.albums;
    albums.sort_by_key(|album| std::cmp::Reverse(album.year.unwrap_or(0)));
    let (full, short): (Vec<_>, Vec<_>) = albums.iter().partition(|album| album.song_count.unwrap_or(0) > 3);
    let shelf = |title, albums: Vec<&Album>| cards::shelf(title, None, albums.into_iter().map(|album| cards::album(album, Some(170))));
    sections.extend([shelf(tr("Álbumes"), full), shelf(tr("Sencillos y EP"), short)].into_iter().flatten().map(Cast::upcast));
    let page = cards::page(sections);
    page.add_css_class("artist-page");
    page
}

fn artist_hero(artist: &Artist) -> gtk::Widget {
    let artwork = Artwork::new(Shape::Fill, 0.0, cards::MICROPHONE).with_url(app().cover_url(Some(artist.cover()), 1000));
    artwork.set_size_request(-1, 380);
    let name = paragraph(&artist.name, &["artist-name"], 2);
    name.set_hexpand(true);
    name.set_valign(gtk::Align::End);
    let play = gtk::Button::builder().icon_name("dromedary-play-symbolic").tooltip_text(tr("Reproducir")).css_classes(["circular", "suggested-action", "big-play"]).valign(gtk::Align::End).build();
    let artist = artist.name.clone();
    play.connect_clicked(move |_| {
        let artist = artist.clone();
        attempt(async move {
            let client = app().subsonic()?;
            let songs = background(async move { client.top_songs(&artist, 50).await }).await?;
            app().play(&songs, 0, true);
            Ok(())
        });
    });
    let shade = row(12).with(&name).with(&play);
    shade.add_css_class("hero-shade");
    shade.add_css_class("square");
    let overlay = gtk::Overlay::builder().child(&artwork).build();
    overlay.add_overlay(&shade);
    overlay.upcast()
}

// MARK: Genre and album lists

pub fn genre(name: String) -> Page {
    let title = name.clone();
    let content = loadable(
        {
            let name = name.clone();
            move || {
                let name = name.clone();
                async move {
                    let client = app().subsonic()?;
                    background(async move { client.albums_by_genre(&name, 100).await }).await
                }
            }
        },
        move |albums: Vec<Album>| {
            let name = name.clone();
            let buttons = play_shuffle_buttons(move |shuffled| {
                let name = name.clone();
                attempt(async move {
                    let client = app().subsonic()?;
                    let count = if shuffled { 300 } else { 100 };
                    let songs = background(async move { client.songs_by_genre(&name, count).await }).await?;
                    app().play(&songs, 0, shuffled);
                    Ok(())
                });
            });
            cards::page([cards::margins(&buttons), cards::margins(&small_album_grid(&albums))])
        },
    );
    Page::new(&title, &content)
}

/// For a few dozen albums inside a longer page.
pub fn small_album_grid(albums: &[Album]) -> gtk::Box {
    grid::adaptive(150, 220, 16, 20).with_all(albums.iter().map(|album| cards::album(album, None)))
}

pub fn albums(title: &str, list: AlbumList) -> Page {
    let content = loadable(
        move || async move {
            let client = app().subsonic()?;
            background(async move { client.albums(list, 500).await }).await
        },
        cards::album_grid,
    );
    Page::new(title, &content)
}
