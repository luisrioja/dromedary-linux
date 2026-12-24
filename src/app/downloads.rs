//! Offline downloads of Navidrome songs: original files plus a JSON index of song metadata.

use super::{app, spawn};
use crate::api::subsonic::Song;
use crate::core::RUNTIME;
use crate::core::config::{paths, write_atomic};
use crate::core::http::{CLIENT, Error};
use crate::core::i18n::tr;
use gtk::glib;
use gtk::glib::prelude::*;
use gtk::glib::subclass::prelude::*;
use std::cell::RefCell;
use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};
use std::sync::LazyLock;
use std::time::{Duration, Instant};
use tokio::io::AsyncWriteExt;
use tokio::sync::Semaphore;

pub struct Active {
    pub title: String,
    pub fraction: f64,
    task: tokio::task::AbortHandle,
}

mod imp {
    use super::*;
    use gtk::glib::subclass::Signal;
    use std::sync::OnceLock;

    #[derive(Default)]
    pub struct Downloads {
        pub(super) done: RefCell<HashMap<String, Song>>,
        pub(super) active: RefCell<BTreeMap<String, Active>>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for Downloads {
        const NAME: &'static str = "DromedaryDownloads";
        type Type = super::Downloads;
    }

    impl ObjectImpl for Downloads {
        fn signals() -> &'static [Signal] {
            static SIGNALS: OnceLock<Vec<Signal>> = OnceLock::new();
            // "changed": a download started, ended or was removed. "progress": bytes arrived.
            SIGNALS.get_or_init(|| vec![Signal::builder("changed").build(), Signal::builder("progress").build()])
        }
    }
}

glib::wrapper! {
    pub struct Downloads(ObjectSubclass<imp::Downloads>);
}

fn directory() -> PathBuf {
    paths().data.join("downloads")
}

/// Ids and suffixes come from the server: keep them from naming anything outside the folder.
fn file_name(id: &str, suffix: Option<&str>) -> String {
    let clean = |text: &str| text.chars().map(|c| if c.is_ascii_alphanumeric() || c == '-' || c == '_' { c } else { '_' }).collect::<String>();
    format!("{}.{}", clean(id), clean(suffix.unwrap_or("mp3")))
}

fn path_for(song: &Song) -> PathBuf {
    directory().join(file_name(&song.id, song.suffix.as_deref()))
}

impl Downloads {
    pub fn load() -> Self {
        let this: Self = glib::Object::new();
        let index = std::fs::read(directory().join("index.json")).ok().and_then(|data| serde_json::from_slice::<HashMap<String, Song>>(&data).ok());
        if let Some(mut index) = index {
            index.retain(|_, song| path_for(song).exists());
            this.imp().done.replace(index);
        }
        this
    }

    /// By artist, album, disc and track.
    pub fn songs(&self) -> Vec<Song> {
        let mut songs: Vec<Song> = self.imp().done.borrow().values().cloned().collect();
        songs.sort_by(|a, b| {
            let key = |song: &Song| (song.artist.clone(), song.album.clone(), song.disc_number, song.track);
            key(a).cmp(&key(b))
        });
        songs
    }

    pub fn total_bytes(&self) -> i64 {
        self.imp().done.borrow().values().filter_map(|song| song.size).sum()
    }

    pub fn contains(&self, id: &str) -> bool {
        self.imp().done.borrow().contains_key(id)
    }

    pub fn local_path(&self, id: &str) -> Option<PathBuf> {
        // Checked every time: the user may have deleted the file by hand.
        self.imp().done.borrow().get(id).map(path_for).filter(|path| path.exists())
    }

    pub fn for_each_active(&self, mut visit: impl FnMut(&str, &Active)) {
        self.imp().active.borrow().iter().for_each(|(id, active)| visit(id, active));
    }

    pub fn active_count(&self) -> usize {
        self.imp().active.borrow().len()
    }

    pub fn download<'a>(&self, songs: impl IntoIterator<Item = &'a Song>) {
        let Ok(client) = app().subsonic() else { return };
        for song in songs {
            if self.contains(&song.id) || self.imp().active.borrow().contains_key(&song.id) {
                continue;
            }
            let Some(url) = client.download_url(&song.id) else { continue };
            let (send, progress) = async_channel::bounded(1);
            let path = path_for(song);
            let size = song.size;
            let task = RUNTIME.spawn(async move { fetch(url, &path, size, send).await });
            let active = Active { title: song.title.clone(), fraction: 0.0, task: task.abort_handle() };
            self.imp().active.borrow_mut().insert(song.id.clone(), active);
            let (this, id) = (self.clone(), song.id.clone());
            spawn(async move {
                while let Ok(fraction) = progress.recv().await {
                    if let Some(active) = this.imp().active.borrow_mut().get_mut(&id) {
                        active.fraction = fraction;
                    }
                    this.emit_by_name::<()>("progress", &[]);
                }
            });
            let (this, song) = (self.clone(), song.clone());
            spawn(async move {
                let result = task.await;
                this.imp().active.borrow_mut().remove(&song.id);
                match result {
                    Ok(Ok(bytes)) => {
                        let song = Song { size: song.size.or(Some(bytes)), ..song };
                        this.imp().done.borrow_mut().insert(song.id.clone(), song);
                        this.save();
                    }
                    Ok(Err(error)) => app().toast(&format!("{}: {error}", tr("Falló la descarga"))),
                    // Cancelled.
                    Err(_) => {}
                }
                this.emit_by_name::<()>("changed", &[]);
            });
        }
        self.emit_by_name::<()>("changed", &[]);
    }

    /// Deletes a download, or cancels it if it's still coming.
    pub fn remove(&self, id: &str) {
        if let Some(active) = self.imp().active.borrow().get(id) {
            active.task.abort();
        }
        let song = self.imp().done.borrow_mut().remove(id);
        if let Some(song) = song {
            let _ = std::fs::remove_file(path_for(&song));
            self.save();
        }
        self.emit_by_name::<()>("changed", &[]);
    }

    fn save(&self) {
        let saved = serde_json::to_vec(&*self.imp().done.borrow())
            .map_err(std::io::Error::other)
            .and_then(|json| write_atomic(&directory().join("index.json"), &json, false));
        if let Err(error) = saved {
            eprintln!("dromedary: downloads: {error}");
        }
    }
}

async fn fetch(url: reqwest::Url, path: &Path, expected: Option<i64>, progress: async_channel::Sender<f64>) -> Result<i64, Error> {
    static SLOTS: LazyLock<Semaphore> = LazyLock::new(|| Semaphore::new(3));
    /// Removes the partial file if the download fails or is cancelled.
    struct Partial(PathBuf);
    impl Drop for Partial {
        fn drop(&mut self) {
            let _ = std::fs::remove_file(&self.0);
        }
    }
    let _slot = SLOTS.acquire().await;
    let disk = |error: std::io::Error| Error::Server(error.to_string());
    let mut response = CLIENT.get(url).send().await?;
    if !response.status().is_success() {
        return Err(Error::Status(response.status().as_u16(), None));
    }
    // Subsonic reports errors as a small JSON or XML document with status 200.
    let kind = response.headers().get("content-type").and_then(|value| value.to_str().ok()).unwrap_or_default();
    if kind.starts_with("application/json") || kind.contains("xml") {
        return Err(Error::Decoding(kind.to_owned()));
    }
    let total = response.content_length().map(|length| length as f64).or(expected.map(|size| size as f64));
    tokio::fs::create_dir_all(directory()).await.map_err(disk)?;
    let partial = Partial(path.with_extension("part"));
    let mut file = tokio::fs::File::create(&partial.0).await.map_err(disk)?;
    let (mut received, mut reported) = (0u64, Instant::now());
    while let Some(chunk) = response.chunk().await? {
        file.write_all(&chunk).await.map_err(disk)?;
        received += chunk.len() as u64;
        if reported.elapsed() > Duration::from_millis(150) {
            reported = Instant::now();
            let _ = progress.try_send(total.map_or(0.0, |total| (received as f64 / total).min(1.0)));
        }
    }
    file.sync_all().await.map_err(disk)?;
    tokio::fs::rename(&partial.0, path).await.map_err(disk)?;
    Ok(received as i64)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn file_names_cannot_escape_the_folder() {
        assert_eq!(file_name("aZ-9_", Some("flac")), "aZ-9_.flac");
        assert_eq!(file_name("../../.bashrc", Some("/x")), "_______bashrc._x");
        assert_eq!(file_name("a", None), "a.mp3");
    }
}
