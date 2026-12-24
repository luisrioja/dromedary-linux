//! Audiobookshelf client focused on podcasts. Logs in with username/password and keeps the bearer token.

use crate::core::config::Server;
use crate::core::http::{Date, Error, Http, Result, decode, null_default};
use crate::core::i18n::tr;
use reqwest::{Method, Url};
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::cmp::Reverse;
use std::sync::{Arc, RwLock};

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
struct Library {
    id: String,
    media_type: String,
}

#[derive(Clone, Debug, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct Metadata {
    pub title: Option<String>,
    pub author: Option<String>,
    pub description: Option<String>,
}

#[derive(Clone, Debug, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct AudioFile {
    pub ino: Option<String>,
    pub duration: Option<f64>,
}

#[derive(Clone, Debug, Default, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct AudioTrack {
    pub content_url: Option<String>,
    pub duration: Option<f64>,
}

#[derive(Clone, Debug, Default, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Episode {
    pub id: String,
    pub library_item_id: Option<String>,
    pub title: String,
    pub subtitle: Option<String>,
    pub description: Option<String>,
    pub published_at: Date,
    pub duration: Option<f64>,
    pub audio_file: Option<AudioFile>,
    pub audio_track: Option<AudioTrack>,
    /// Present on `recent-episodes` results.
    pub podcast: Option<PodcastRef>,
}

#[derive(Clone, Debug, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct PodcastRef {
    pub metadata: Option<Metadata>,
}

impl Episode {
    pub fn total_duration(&self) -> f64 {
        self.duration
            .or(self.audio_file.as_ref().and_then(|file| file.duration))
            .or(self.audio_track.as_ref().and_then(|track| track.duration))
            .unwrap_or(0.0)
    }

    pub fn podcast_title(&self) -> Option<&str> {
        self.podcast.as_ref()?.metadata.as_ref()?.title.as_deref()
    }
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(default)]
pub struct Media {
    pub metadata: Metadata,
    #[serde(deserialize_with = "null_default")]
    pub episodes: Vec<Episode>,
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(default)]
pub struct Podcast {
    pub id: String,
    pub media: Media,
}

impl Podcast {
    pub fn title(&self) -> &str {
        self.media.metadata.title.as_deref().unwrap_or(tr("Podcast"))
    }

    /// Newest first.
    pub fn sort_episodes(&mut self) {
        self.media.episodes.sort_by_key(|episode| Reverse(episode.published_at));
    }
}

#[derive(Clone, Debug, Default, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Progress {
    pub library_item_id: String,
    pub episode_id: Option<String>,
    pub current_time: Option<f64>,
    pub is_finished: bool,
}

impl Progress {
    /// Where to continue: finished episodes start over.
    pub fn resume_at(&self) -> f64 {
        if self.is_finished { 0.0 } else { self.current_time.unwrap_or(0.0) }
    }
}

#[derive(Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
struct User {
    token: Option<String>,
    access_token: Option<String>,
    #[serde(deserialize_with = "null_default")]
    media_progress: Vec<Progress>,
}

#[derive(Clone, Default)]
struct Session {
    /// For API calls; short-lived on recent servers.
    bearer: String,
    /// For media URLs, which the player keeps open for hours: the long-lived token when there is one.
    media: String,
}

#[derive(Clone)]
pub struct Audiobookshelf(Arc<Inner>);

struct Inner {
    base: Url,
    username: String,
    password: String,
    session: RwLock<Option<Session>>,
}

impl Audiobookshelf {
    pub fn new(server: &Server, password: &str) -> Option<Self> {
        if server.username.is_empty() {
            return None;
        }
        Some(Self(Arc::new(Inner {
            base: server.base_url()?,
            username: server.username.clone(),
            password: password.into(),
            session: RwLock::new(None),
        })))
    }

    // MARK: Auth

    pub async fn login(&self) -> Result<()> {
        #[derive(Deserialize)]
        struct Login {
            user: User,
        }
        let body = json!({ "username": self.0.username, "password": self.0.password });
        let data = Http::new(self.0.base.clone()).bytes(Method::POST, "/login", &[], Some(&body)).await?;
        let user = decode::<Login>(&data)?.user;
        let bearer = user.access_token.clone().or(user.token.clone())
            .ok_or_else(|| Error::Server(tr("Audiobookshelf no devolvió token").into()))?;
        let media = user.token.unwrap_or_else(|| bearer.clone());
        *self.0.session.write().unwrap() = Some(Session { bearer, media });
        Ok(())
    }

    fn session(&self) -> Option<Session> {
        self.0.session.read().unwrap().clone()
    }

    async fn authorized(&self) -> Result<Http> {
        if self.session().is_none() {
            self.login().await?;
        }
        let bearer = self.session().unwrap_or_default().bearer;
        Ok(Http::new(self.0.base.clone()).with_header("authorization", &format!("Bearer {bearer}")))
    }

    /// Retries once after logging in again when the token expired.
    async fn send<B: Serialize>(&self, method: Method, path: &str, query: &[(&str, &str)], body: Option<&B>) -> Result<Vec<u8>> {
        match self.authorized().await?.bytes(method.clone(), path, query, body).await {
            Err(Error::Status(401, _)) => {
                self.login().await?;
                self.authorized().await?.bytes(method, path, query, body).await
            }
            result => result,
        }
    }

    async fn get<T: DeserializeOwned>(&self, path: &str, query: &[(&str, &str)]) -> Result<T> {
        decode(&self.send(Method::GET, path, query, None::<&Value>).await?)
    }

    // MARK: Podcasts

    async fn libraries(&self) -> Result<Vec<Library>> {
        #[derive(Deserialize)]
        struct Response {
            libraries: Vec<Library>,
        }
        let response: Response = self.get("/api/libraries", &[]).await?;
        Ok(response.libraries.into_iter().filter(|library| library.media_type == "podcast").collect())
    }

    /// Every podcast across all podcast libraries.
    pub async fn podcasts(&self) -> Result<Vec<Podcast>> {
        #[derive(Deserialize)]
        struct Response {
            results: Vec<Podcast>,
        }
        let mut podcasts = Vec::new();
        for library in self.libraries().await? {
            let path = format!("/api/libraries/{}/items", library.id);
            let page: Response = self.get(&path, &[("sort", "media.metadata.title"), ("limit", "500")]).await?;
            podcasts.extend(page.results);
        }
        Ok(podcasts)
    }

    pub async fn podcast(&self, id: &str) -> Result<Podcast> {
        let mut podcast: Podcast = self.get(&format!("/api/items/{id}"), &[("expanded", "1")]).await?;
        podcast.sort_episodes();
        Ok(podcast)
    }

    /// Newest first.
    pub async fn recent_episodes(&self, limit: u32) -> Result<Vec<Episode>> {
        #[derive(Deserialize)]
        struct Response {
            episodes: Vec<Episode>,
        }
        let mut episodes = Vec::new();
        for library in self.libraries().await? {
            let path = format!("/api/libraries/{}/recent-episodes", library.id);
            let page: Response = self.get(&path, &[("limit", &limit.to_string())]).await?;
            episodes.extend(page.episodes);
        }
        episodes.sort_by_key(|episode| Reverse(episode.published_at));
        Ok(episodes)
    }

    // MARK: Progress

    pub async fn progress(&self) -> Result<Vec<Progress>> {
        Ok(self.get::<User>("/api/me", &[]).await?.media_progress)
    }

    pub async fn update_progress(&self, item: &str, episode: &str, current: f64, duration: f64, finished: bool) -> Result<()> {
        let progress = if duration > 0.0 { (current / duration).min(1.0) } else { 0.0 };
        let body = json!({
            "currentTime": current, "duration": duration,
            "progress": if finished { 1.0 } else { progress }, "isFinished": finished || progress > 0.98,
        });
        self.send(Method::PATCH, &format!("/api/me/progress/{item}/{episode}"), &[], Some(&body)).await.map(drop)
    }

    // MARK: URLs

    pub async fn stream_url(&self, item: &str, episode: &Episode) -> Result<String> {
        self.authorized().await?;
        let path = match (&episode.audio_file, &episode.audio_track) {
            (Some(AudioFile { ino: Some(ino), .. }), _) => format!("/api/items/{item}/file/{ino}"),
            (_, Some(AudioTrack { content_url: Some(url), .. })) => url.clone(),
            _ => return Err(Error::Server(tr("Episodio sin audio").into())),
        };
        self.media_url(&path, &[])
    }

    /// Only available after the first request has logged in, which every podcast screen does to load.
    pub fn cover_url(&self, item: &str) -> Option<String> {
        self.session()?;
        self.media_url(&format!("/api/items/{item}/cover"), &[("width", "600")]).ok()
    }

    fn media_url(&self, path: &str, query: &[(&str, &str)]) -> Result<String> {
        let token = self.session().unwrap_or_default().media;
        let mut all = vec![("token", token.as_str())];
        all.extend_from_slice(query);
        Http::new(self.0.base.clone()).url(path, &all).map(String::from)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn decodes_podcast_with_millisecond_dates() {
        let path = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/fixtures/absPodcast.json");
        let mut podcast: Podcast = decode(&std::fs::read(path).unwrap()).unwrap();
        podcast.sort_episodes();
        assert_eq!(podcast.title(), "Podcast de prueba");
        let ids: Vec<_> = podcast.media.episodes.iter().map(|episode| episode.id.as_str()).collect();
        assert_eq!(ids, ["ep-2", "ep-1"]);
        assert_eq!(podcast.media.episodes[0].published_at, Date(Some(1_760_000_000)));
        assert_eq!(podcast.media.episodes[0].total_duration(), 1800.0);
    }

    #[test]
    fn finished_episodes_start_over() {
        let progress = Progress { current_time: Some(120.0), ..Default::default() };
        assert_eq!(progress.resume_at(), 120.0);
        assert_eq!(Progress { is_finished: true, ..progress }.resume_at(), 0.0);
    }
}
