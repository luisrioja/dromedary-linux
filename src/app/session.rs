//! Remembers what was playing, so "play" from a media key or the terminal picks it up after a restart.

use super::{App, app, spawn};
use crate::core::background;
use crate::core::config::{paths, write_atomic};
use crate::player::Session;
use crate::player::item::{Item, Source};
use gtk::glib;
use gtk::glib::prelude::*;
use std::cell::Cell;
use std::path::PathBuf;
use std::rc::Rc;
use std::time::Duration;

fn file() -> PathBuf {
    paths().state.join("session.json")
}

pub fn keep_saved(app: &'static App) {
    let pending = Rc::new(Cell::new(false));
    for signal in ["track", "queue", "state", "seeked"] {
        let pending = pending.clone();
        app.player.connect_local(signal, false, move |_| {
            if !pending.replace(true) {
                let pending = pending.clone();
                glib::timeout_add_local_once(Duration::from_secs(2), move || {
                    pending.set(false);
                    save();
                });
            }
            None
        });
    }
}

/// Keeps the last session when nothing is loaded.
pub fn save() {
    if let Some(session) = app().player.session()
        && let Ok(json) = serde_json::to_vec(&session)
        && let Err(error) = write_atomic(&file(), &json, false)
    {
        eprintln!("dromedary: session: {error}");
    }
}

/// Plays the saved session, skipping its first `skip` items.
pub fn restore(skip: usize) {
    spawn(async move {
        let app = app();
        app.wait_until_ready().await;
        let Some(session) = std::fs::read(file()).ok().and_then(|data| serde_json::from_slice::<Session>(&data).ok()) else { return };
        let start = skip.min(session.items.len().saturating_sub(1));
        app.player.set_repeat(session.repeat);
        play_items(session.items, start, false, if start == 0 { session.position } else { 0.0 }).await;
    });
}

/// Plays here items that come without addresses: saved, or from another device.
pub async fn play_items(items: Vec<Item>, start: usize, shuffled: bool, position: f64) {
    match items.get(start) {
        Some(item) if item.source != Source::Song => restore_other(item, position).await,
        Some(_) => {
            let before = items[..start].iter().filter(|item| item.source != Source::Song).count();
            let songs = items.into_iter().filter(|item| item.source == Source::Song).filter_map(with_urls).collect();
            app().player.play(songs, start - before, shuffled, position);
        }
        None => {}
    }
}

pub fn with_urls(mut item: Item) -> Option<Item> {
    let app = app();
    let client = app.subsonic().ok()?;
    item.stream_url = client.stream_url(&item.id, app.config.borrow().max_bit_rate)?;
    item.artwork_url = item.cover_id.as_deref().and_then(|cover| client.cover_url(cover, 600));
    Some(item)
}

async fn restore_other(item: &Item, position: f64) {
    let app = app();
    match (item.source, item.cover_id.clone()) {
        (Source::Podcast, Some(podcast)) => {
            let Ok(client) = app.audiobookshelf() else { return };
            let id = podcast.clone();
            let Ok(found) = background(async move { client.podcast(&id).await }).await else { return };
            let title = found.title().to_owned();
            if let Some(episode) = found.media.episodes.into_iter().find(|episode| episode.id == item.id) {
                app.play_episode(episode, podcast, title, position).await;
            }
        }
        (Source::Radio, _) => super::commands::play_station(Some(item.id.clone())).await,
        _ => {}
    }
}
