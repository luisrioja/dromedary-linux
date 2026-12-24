//! Looks for new Audiobookshelf podcast episodes and notifies for the podcasts whose bell is on.
//! Runs every few minutes while the app is open, and from a systemd timer (`dromedary check-podcasts`).

use super::app;
use crate::api::audiobookshelf::{Audiobookshelf, Episode};
use crate::core::config::{Config, Service, paths, write_atomic};
use crate::core::i18n::{tr, trf};
use crate::core::{background, secrets};
use gtk::gio;
use gtk::glib::Variant;
use gtk::glib::variant::ToVariant;
use gtk::prelude::*;
use std::collections::{HashMap, HashSet};
use std::path::PathBuf;

fn seen_file() -> PathBuf {
    paths().state.join("episodes.json")
}

/// Records every episode as seen and returns the ones that weren't.
fn new_episodes(episodes: Vec<Episode>, previous: Option<Vec<String>>) -> (Vec<Episode>, Vec<String>) {
    let mut seen: Vec<String> = episodes.iter().map(|episode| episode.id.clone()).collect();
    let current: HashSet<String> = seen.iter().cloned().collect();
    // The first check only records what exists, so installing the app doesn't notify the whole backlog.
    let Some(previous) = previous else { return (Vec::new(), seen) };
    let known: HashSet<&String> = previous.iter().collect();
    let new = episodes.into_iter().filter(|episode| !known.contains(&episode.id)).collect();
    // Newest first, capped so the list doesn't grow forever.
    seen.extend(previous.iter().filter(|id| !current.contains(*id)).cloned());
    seen.truncate(1000);
    (new, seen)
}

async fn check(client: Audiobookshelf, enabled: &[String]) -> Vec<Episode> {
    let Ok(episodes) = background(async move { client.recent_episodes(50).await }).await else { return Vec::new() };
    let previous = std::fs::read(seen_file()).ok().and_then(|data| serde_json::from_slice(&data).ok());
    let (new, seen) = new_episodes(episodes, previous);
    if let Ok(json) = serde_json::to_vec(&seen) {
        let _ = write_atomic(&seen_file(), &json, false);
    }
    new.into_iter().filter(|episode| episode.library_item_id.as_ref().is_some_and(|id| enabled.contains(id))).collect()
}

fn title(episode: &Episode) -> String {
    trf("Nuevo episodio de %@", &[&episode.podcast_title().unwrap_or(tr("tu podcast"))])
}

/// From the running app: clicking the notification opens Podcasts.
pub async fn check_and_notify(application: &impl IsA<gio::Application>) {
    let Ok(client) = app().audiobookshelf() else { return };
    let enabled = app().config.borrow().notify_podcasts.clone();
    for episode in check(client, &enabled).await {
        let notification = gio::Notification::new(&title(&episode));
        notification.set_body(Some(&episode.title));
        notification.set_default_action("app.podcasts");
        application.send_notification(Some(&format!("episode-{}", episode.id)), &notification);
    }
}

/// Without opening the app; does nothing when it's running, because then it checks by itself.
pub async fn check_headless() -> Result<(), String> {
    let text = |error: gtk::glib::Error| error.message().to_owned();
    let bus = gio::bus_get_future(gio::BusType::Session).await.map_err(text)?;
    let call = async |name: &str, path: &str, interface: &str, method: &str, body: Variant| {
        bus.call_future(Some(name), path, interface, method, Some(&body), None, gio::DBusCallFlags::NONE, 5000).await
    };
    let running = call("org.freedesktop.DBus", "/org/freedesktop/DBus", "org.freedesktop.DBus", "NameHasOwner", (crate::APP_ID,).to_variant()).await;
    if running.ok().and_then(|reply| reply.child_value(0).get::<bool>()) == Some(true) {
        return Ok(());
    }
    let config = Config::load();
    let (Some(server), false) = (config.servers.get(&Service::Audiobookshelf), config.notify_podcasts.is_empty()) else { return Ok(()) };
    let secret = secrets::get(Service::Audiobookshelf).await.ok_or("Audiobookshelf: no password")?;
    let client = Audiobookshelf::new(server, &secret).ok_or("Audiobookshelf: invalid server")?;
    for episode in check(client, &config.notify_podcasts).await {
        let hints: HashMap<String, Variant> = HashMap::from([("desktop-entry".into(), crate::APP_ID.to_variant())]);
        let body = ("Dromedary", 0u32, crate::APP_ID, title(&episode), episode.title, Vec::<String>::new(), hints, -1i32).to_variant();
        let name = "org.freedesktop.Notifications";
        call(name, "/org/freedesktop/Notifications", name, "Notify", body).await.map_err(text)?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn episodes(ids: &[&str]) -> Vec<Episode> {
        ids.iter().map(|id| Episode { id: (*id).into(), ..Default::default() }).collect()
    }

    #[test]
    fn the_first_check_notifies_nothing() {
        let (new, seen) = new_episodes(episodes(&["b", "a"]), None);
        assert!(new.is_empty());
        assert_eq!(seen, ["b", "a"]);
    }

    #[test]
    fn later_checks_report_only_unseen_episodes_and_remember_old_ones() {
        let (new, seen) = new_episodes(episodes(&["c", "b"]), Some(vec!["b".into(), "a".into()]));
        assert_eq!(new.iter().map(|episode| &*episode.id).collect::<Vec<_>>(), ["c"]);
        assert_eq!(seen, ["c", "b", "a"]);
    }
}
