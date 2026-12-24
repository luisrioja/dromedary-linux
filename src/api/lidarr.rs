//! Lidarr API v1 client (`X-Api-Key`).

use crate::core::config::Server;
use crate::core::http::{Date, Error, Http, Result, decode, null_default};
use crate::core::i18n::tr;
use reqwest::Method;
use serde::Deserialize;
use serde_json::{Value, json};
use std::time::Duration;

#[derive(Clone, Debug, Default, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Image {
    pub cover_type: Option<String>,
    pub url: Option<String>,
    pub remote_url: Option<String>,
}

#[derive(Clone, Debug, Default, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Statistics {
    pub total_track_count: Option<i64>,
    pub percent_of_tracks: Option<f64>,
}

#[derive(Clone, Debug, Default, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Artist {
    pub id: i64,
    pub artist_name: String,
    pub foreign_artist_id: String,
    pub overview: Option<String>,
    pub disambiguation: Option<String>,
    pub artist_type: Option<String>,
    #[serde(deserialize_with = "null_default")]
    pub genres: Vec<String>,
    #[serde(deserialize_with = "null_default")]
    pub images: Vec<Image>,
}

impl Artist {
    pub fn in_library(&self) -> bool {
        self.id > 0
    }
}

#[derive(Clone, Debug, Default, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Release {
    pub title: Option<String>,
    pub format: Option<String>,
    pub track_count: Option<i64>,
    #[serde(deserialize_with = "null_default")]
    pub country: Vec<String>,
    #[serde(deserialize_with = "null_default")]
    pub label: Vec<String>,
}

#[derive(Clone, Debug, Default, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Album {
    pub id: i64,
    pub title: String,
    pub foreign_album_id: String,
    pub album_type: Option<String>,
    pub release_date: Date,
    pub overview: Option<String>,
    #[serde(deserialize_with = "null_default")]
    pub images: Vec<Image>,
    pub monitored: bool,
    pub artist: Option<Artist>,
    pub statistics: Option<Statistics>,
    #[serde(deserialize_with = "null_default")]
    pub releases: Vec<Release>,
    /// Milliseconds.
    pub duration: Option<i64>,
}

impl Album {
    pub fn in_library(&self) -> bool {
        self.id > 0
    }
    pub fn percent(&self) -> f64 {
        self.statistics.as_ref().and_then(|statistics| statistics.percent_of_tracks).unwrap_or(0.0)
    }
    pub fn downloaded(&self) -> bool {
        self.percent() >= 100.0
    }
    pub fn artist_name(&self) -> &str {
        self.artist.as_ref().map_or("", |artist| &artist.artist_name)
    }
}

/// Item from `/api/v1/search`: either an artist or an album.
#[derive(Clone, Debug, Default, Deserialize)]
#[serde(default)]
pub struct SearchItem {
    pub artist: Option<Artist>,
    pub album: Option<Album>,
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct QualityProfile {
    pub id: i64,
    pub name: String,
    pub upgrade_allowed: bool,
    #[serde(deserialize_with = "null_default")]
    pub items: Vec<QualityItem>,
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(default)]
pub struct QualityItem {
    pub name: Option<String>,
    pub quality: Option<Quality>,
    #[serde(deserialize_with = "null_default")]
    pub items: Vec<QualityItem>,
    pub allowed: bool,
}

#[derive(Clone, Debug, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct Quality {
    pub id: i64,
    pub name: Option<String>,
}

impl QualityProfile {
    /// Allowed quality names, highest preference first (Lidarr lists lowest first).
    pub fn allowed_qualities(&self) -> Vec<String> {
        let name = |item: &QualityItem| item.quality.as_ref().and_then(|quality| quality.name.clone());
        self.items
            .iter()
            .rev()
            .filter(|item| item.allowed)
            .flat_map(|item| {
                if item.items.is_empty() {
                    name(item).or_else(|| item.name.clone()).into_iter().collect::<Vec<_>>()
                } else {
                    item.items.iter().filter_map(name).collect()
                }
            })
            .collect()
    }
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(default)]
pub struct MetadataProfile {
    pub id: i64,
    pub name: String,
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct RootFolder {
    pub path: String,
    pub free_space: Option<i64>,
    pub default_quality_profile_id: Option<i64>,
    pub default_metadata_profile_id: Option<i64>,
}

#[derive(Clone, Debug, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct QualityInfo {
    pub quality: Option<Quality>,
}

impl QualityInfo {
    pub fn name(&self) -> &str {
        self.quality.as_ref().and_then(|quality| quality.name.as_deref()).unwrap_or(tr("Desconocida"))
    }
}

/// A result of an interactive search (`GET /release`).
#[derive(Clone, Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct IndexerRelease {
    pub guid: String,
    pub title: String,
    pub quality: Option<QualityInfo>,
    pub size: Option<i64>,
    pub seeders: Option<i64>,
    pub leechers: Option<i64>,
    pub protocol: Option<String>,
    pub indexer: Option<String>,
    pub indexer_id: i64,
    pub age: Option<i64>,
    pub age_hours: Option<f64>,
    pub approved: bool,
    pub rejected: bool,
    #[serde(deserialize_with = "null_default")]
    pub rejections: Vec<String>,
    pub custom_format_score: Option<i64>,
}

impl IndexerRelease {
    pub fn is_torrent(&self) -> bool {
        self.protocol.as_deref() == Some("torrent")
    }
    pub fn quality_name(&self) -> &str {
        self.quality.as_ref().map_or("?", |quality| quality.name())
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ReleaseSort {
    #[default]
    Score,
    Size,
    Seeders,
    Age,
    Quality,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ProtocolFilter {
    #[default]
    All,
    Torrent,
    Usenet,
}

#[derive(Clone, Debug, Default)]
pub struct ReleaseFilter {
    pub qualities: Vec<String>,
    pub protocol: ProtocolFilter,
    pub show_rejected: bool,
    pub min_seeders: i64,
    pub sort: ReleaseSort,
}

impl ReleaseFilter {
    pub fn apply<'a>(&self, releases: &'a [IndexerRelease]) -> Vec<&'a IndexerRelease> {
        let mut visible: Vec<_> = releases
            .iter()
            .filter(|release| self.show_rejected || !release.rejected)
            .filter(|release| self.qualities.is_empty() || self.qualities.iter().any(|name| name == release.quality_name()))
            .filter(|release| match self.protocol {
                ProtocolFilter::All => true,
                ProtocolFilter::Torrent => release.is_torrent(),
                ProtocolFilter::Usenet => !release.is_torrent(),
            })
            .filter(|release| !release.is_torrent() || release.seeders.unwrap_or(0) >= self.min_seeders)
            .collect();
        let quality = |release: &IndexerRelease| release.quality.as_ref().and_then(|info| info.quality.as_ref()).map_or(0, |quality| quality.id);
        match self.sort {
            ReleaseSort::Score => visible.sort_by_key(|release| {
                std::cmp::Reverse((release.approved, release.custom_format_score.unwrap_or(0), release.seeders.unwrap_or(0)))
            }),
            ReleaseSort::Size => visible.sort_by_key(|release| std::cmp::Reverse(release.size)),
            ReleaseSort::Seeders => visible.sort_by_key(|release| std::cmp::Reverse(release.seeders)),
            ReleaseSort::Age => visible.sort_by(|a, b| a.age_hours.unwrap_or(0.0).total_cmp(&b.age_hours.unwrap_or(0.0))),
            ReleaseSort::Quality => visible.sort_by_key(|release| std::cmp::Reverse(quality(release))),
        }
        visible
    }
}

#[derive(Clone, Debug, Default, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct QueueItem {
    pub id: i64,
    pub title: Option<String>,
    pub status: Option<String>,
    pub tracked_download_status: Option<String>,
    pub tracked_download_state: Option<String>,
    pub size: Option<f64>,
    pub sizeleft: Option<f64>,
    pub timeleft: Option<String>,
    pub download_client: Option<String>,
    pub quality: Option<QualityInfo>,
    pub album: Option<Album>,
    pub artist: Option<Artist>,
    #[serde(deserialize_with = "null_default")]
    pub status_messages: Vec<StatusMessage>,
    pub error_message: Option<String>,
}

#[derive(Clone, Debug, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct StatusMessage {
    #[serde(deserialize_with = "null_default")]
    pub messages: Vec<String>,
}

impl QueueItem {
    pub fn progress(&self) -> f64 {
        match self.size {
            Some(size) if size > 0.0 => (1.0 - self.sizeleft.unwrap_or(size) / size).clamp(0.0, 1.0),
            _ => 0.0,
        }
    }

    pub fn has_problem(&self) -> bool {
        matches!(self.tracked_download_status.as_deref(), Some("warning" | "error")) || self.status.as_deref() == Some("failed")
    }

    pub fn problem(&self) -> Option<String> {
        if let Some(error) = self.error_message.as_ref().filter(|error| !error.is_empty()) {
            return Some(error.clone());
        }
        let messages: Vec<_> = self.status_messages.iter().flat_map(|status| status.messages.iter().cloned()).collect();
        (!messages.is_empty()).then(|| messages.join("\n"))
    }
}

#[derive(Clone, Debug, Default, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct HistoryItem {
    pub id: i64,
    pub event_type: Option<String>,
    pub date: Date,
    pub source_title: Option<String>,
    pub quality: Option<QualityInfo>,
    pub album: Option<Album>,
    pub artist: Option<Artist>,
}

#[derive(Deserialize)]
struct Page<T> {
    records: Vec<T>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Monitor {
    All,
    Future,
    Missing,
    Existing,
    Latest,
    First,
    None,
}

impl Monitor {
    pub const ALL: [Monitor; 7] =
        [Monitor::All, Monitor::Future, Monitor::Missing, Monitor::Existing, Monitor::Latest, Monitor::First, Monitor::None];

    fn id(self) -> &'static str {
        ["all", "future", "missing", "existing", "latest", "first", "none"][self as usize]
    }

    pub fn label(self) -> &'static str {
        match self {
            Monitor::All => tr("Todos los álbumes"),
            Monitor::Future => tr("Álbumes futuros"),
            Monitor::Missing => tr("Álbumes que faltan"),
            Monitor::Existing => tr("Álbumes existentes"),
            Monitor::Latest => tr("Último álbum"),
            Monitor::First => tr("Primer álbum"),
            Monitor::None => tr("Ninguno"),
        }
    }
}

/// Library placement settings chosen in the UI before adding to Lidarr.
#[derive(Clone, Debug)]
pub struct AddOptions {
    pub quality_profile: i64,
    pub metadata_profile: i64,
    pub root_folder: String,
    pub monitor: Monitor,
    pub search_now: bool,
}

#[derive(Clone)]
pub struct Lidarr {
    http: Http,
    api_key: String,
}

impl Lidarr {
    pub fn new(server: &Server, api_key: &str) -> Option<Self> {
        if api_key.is_empty() {
            return None;
        }
        Some(Self { http: Http::new(server.base_url()?).with_header("x-api-key", api_key), api_key: api_key.into() })
    }

    pub async fn status(&self) -> Result<()> {
        self.http.bytes(Method::GET, "/api/v1/system/status", &[], None::<&()>).await.map(drop)
    }

    // MARK: Search

    pub async fn search(&self, term: &str) -> Result<Vec<SearchItem>> {
        self.http.get("/api/v1/search", &[("term", term)]).await
    }

    /// Albums of an artist, from the library if Lidarr already tracks it, otherwise from a metadata lookup.
    pub async fn albums(&self, artist: &Artist) -> Result<Vec<Album>> {
        if artist.in_library() {
            return self.library_albums(artist.id).await;
        }
        let known: Vec<Artist> = self.http.get("/api/v1/artist", &[("mbId", &artist.foreign_artist_id)]).await?;
        if let Some(existing) = known.iter().find(|known| known.foreign_artist_id == artist.foreign_artist_id && known.in_library()) {
            return self.library_albums(existing.id).await;
        }
        let found: Vec<Album> = self.http.get("/api/v1/album/lookup", &[("term", &artist.artist_name)]).await?;
        let same = |album: &Album| album.artist.as_ref().is_some_and(|other| other.foreign_artist_id == artist.foreign_artist_id);
        Ok(found.into_iter().filter(same).collect())
    }

    async fn library_albums(&self, artist: i64) -> Result<Vec<Album>> {
        self.http.get("/api/v1/album", &[("artistId", &artist.to_string()), ("includeAllArtistAlbums", "true")]).await
    }

    pub async fn album(&self, id: i64) -> Result<Album> {
        self.http.get(&format!("/api/v1/album/{id}"), &[]).await
    }

    pub async fn quality_profiles(&self) -> Result<Vec<QualityProfile>> {
        self.http.get("/api/v1/qualityprofile", &[]).await
    }
    pub async fn metadata_profiles(&self) -> Result<Vec<MetadataProfile>> {
        self.http.get("/api/v1/metadataprofile", &[]).await
    }
    pub async fn root_folders(&self) -> Result<Vec<RootFolder>> {
        self.http.get("/api/v1/rootfolder", &[]).await
    }

    // MARK: Adding

    async fn lookup(&self, kind: &str, id_key: &str, foreign_id: &str) -> Result<Option<Value>> {
        let term = format!("lidarr:{foreign_id}");
        let mut found: Vec<Value> = self.http.get(&format!("/api/v1/{kind}/lookup"), &[("term", &term)]).await?;
        let index = found.iter().position(|value| value[id_key] == foreign_id).unwrap_or(0);
        Ok((!found.is_empty()).then(|| found.swap_remove(index)))
    }

    /// Adds an artist from a lookup result. Lidarr expects the lookup object posted back with placement fields.
    pub async fn add_artist(&self, foreign_id: &str, options: &AddOptions) -> Result<Artist> {
        let mut body = self.lookup("artist", "foreignArtistId", foreign_id).await?
            .ok_or_else(|| Error::Server(tr("Lidarr no encontró el artista").into()))?;
        fill_artist(&mut body, options);
        decode(&self.http.bytes(Method::POST, "/api/v1/artist", &[], Some(&body)).await?)
    }

    /// Adds a single album (and its artist, unmonitored apart from this album) and optionally searches for it.
    pub async fn add_album(&self, foreign_id: &str, options: &AddOptions) -> Result<Album> {
        let mut body = self.lookup("album", "foreignAlbumId", foreign_id).await?
            .ok_or_else(|| Error::Server(tr("Lidarr no encontró el álbum").into()))?;
        fill_album(&mut body, options);
        decode(&self.http.bytes(Method::POST, "/api/v1/album", &[], Some(&body)).await?)
    }

    /// For albums already in Lidarr: monitor them and trigger an automatic search.
    pub async fn monitor_and_search(&self, album: i64) -> Result<()> {
        self.http.bytes(Method::PUT, "/api/v1/album/monitor", &[], Some(&json!({ "albumIds": [album], "monitored": true }))).await?;
        self.command(json!({ "name": "AlbumSearch", "albumIds": [album] })).await
    }

    pub async fn search_artist(&self, artist: i64) -> Result<()> {
        self.command(json!({ "name": "ArtistSearch", "artistId": artist })).await
    }

    async fn command(&self, body: Value) -> Result<()> {
        self.http.bytes(Method::POST, "/api/v1/command", &[], Some(&body)).await.map(drop)
    }

    // MARK: Interactive search

    /// Lidarr asks every indexer before answering, which can take well over the usual 30 s.
    pub async fn releases(&self, album: i64) -> Result<Vec<IndexerRelease>> {
        let query = [("albumId", &*album.to_string())];
        decode(&self.http.request(Method::GET, "/api/v1/release", &query, None::<&()>, Some(Duration::from_secs(180))).await?)
    }

    pub async fn grab(&self, release: &IndexerRelease) -> Result<()> {
        let body = json!({ "guid": release.guid, "indexerId": release.indexer_id });
        self.http.request(Method::POST, "/api/v1/release", &[], Some(&body), Some(Duration::from_secs(60))).await.map(drop)
    }

    // MARK: Activity

    pub async fn queue(&self, page_size: u32) -> Result<Vec<QueueItem>> {
        let page: Page<QueueItem> = self.http.get("/api/v1/queue", &[
            ("page", "1"), ("pageSize", &page_size.to_string()),
            ("includeArtist", "true"), ("includeAlbum", "true"), ("includeUnknownArtistItems", "true"),
        ]).await?;
        Ok(page.records)
    }

    pub async fn remove_from_queue(&self, id: i64, blocklist: bool) -> Result<()> {
        let query = [("removeFromClient", "true"), ("blocklist", if blocklist { "true" } else { "false" })];
        self.http.bytes(Method::DELETE, &format!("/api/v1/queue/{id}"), &query, None::<&()>).await.map(drop)
    }

    pub async fn history(&self, page_size: u32) -> Result<Vec<HistoryItem>> {
        let page: Page<HistoryItem> = self.http.get("/api/v1/history", &[
            ("page", "1"), ("pageSize", &page_size.to_string()), ("sortKey", "date"), ("sortDirection", "descending"),
            ("includeArtist", "true"), ("includeAlbum", "true"),
        ]).await?;
        Ok(page.records)
    }

    pub async fn missing(&self, page_size: u32) -> Result<Vec<Album>> {
        let page: Page<Album> = self.http.get("/api/v1/wanted/missing", &[
            ("page", "1"), ("pageSize", &page_size.to_string()), ("sortKey", "releaseDate"), ("sortDirection", "descending"),
            ("includeArtist", "true"), ("monitored", "true"),
        ]).await?;
        Ok(page.records)
    }

    // MARK: Images

    /// Prefers the remote (public) URL; falls back to Lidarr's MediaCover proxy with the API key.
    pub fn image_url(&self, images: &[Image], kind: &str) -> Option<String> {
        let image = images.iter().find(|image| image.cover_type.as_deref() == Some(kind)).or(images.first())?;
        if let Some(remote) = image.remote_url.as_ref().filter(|url| !url.is_empty()) {
            return Some(remote.clone());
        }
        let path = image.url.as_deref()?;
        if path.starts_with("http") {
            return Some(path.into());
        }
        let clean = path.split('?').next().unwrap_or(path);
        self.http.url(clean, &[("apikey", &self.api_key)]).ok().map(String::from)
    }
}

fn fill_artist(body: &mut Value, options: &AddOptions) {
    let none = options.monitor == Monitor::None;
    body["qualityProfileId"] = options.quality_profile.into();
    body["metadataProfileId"] = options.metadata_profile.into();
    body["rootFolderPath"] = options.root_folder.clone().into();
    body["monitored"] = (!none).into();
    body["monitorNewItems"] = if none { "none" } else { "all" }.into();
    body["addOptions"] = json!({ "monitor": options.monitor.id(), "searchForMissingAlbums": options.search_now });
}

fn fill_album(body: &mut Value, options: &AddOptions) {
    if body["artist"].is_object() {
        let artist = &mut body["artist"];
        artist["qualityProfileId"] = options.quality_profile.into();
        artist["metadataProfileId"] = options.metadata_profile.into();
        artist["rootFolderPath"] = options.root_folder.clone().into();
        artist["monitored"] = true.into();
        artist["monitorNewItems"] = "none".into();
        artist["addOptions"] = json!({ "monitor": "none", "searchForMissingAlbums": false });
    }
    body["monitored"] = true.into();
    body["addOptions"] = json!({ "searchForNewAlbum": options.search_now });
}

#[cfg(test)]
mod tests {
    use super::*;

    const FIXTURES: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/fixtures/");

    fn options(monitor: Monitor) -> AddOptions {
        AddOptions { quality_profile: 1, metadata_profile: 2, root_folder: "/music".into(), monitor, search_now: true }
    }

    #[test]
    fn decodes_queue_with_progress() {
        let page: Page<QueueItem> = decode(&std::fs::read(format!("{FIXTURES}lidarrQueue.json")).unwrap()).unwrap();
        let item = &page.records[0];
        assert_eq!(item.album.as_ref().unwrap().title, "Discovery");
        assert!((item.progress() - 0.75).abs() < 0.001);
        assert_eq!(item.quality.as_ref().unwrap().name(), "FLAC");
        assert!(!item.has_problem());
    }

    #[test]
    fn allowed_qualities_are_highest_first() {
        let profiles: Vec<QualityProfile> = decode(&std::fs::read(format!("{FIXTURES}lidarrQualityProfiles.json")).unwrap()).unwrap();
        assert_eq!(profiles[0].allowed_qualities(), ["FLAC 24bit", "FLAC", "MP3-320"]);
    }

    #[test]
    fn posts_the_lookup_back_untouched_apart_from_placement() {
        let mut artist = json!({ "artistName": "Daft Punk", "images": [], "ratings": { "votes": 3 } });
        fill_artist(&mut artist, &options(Monitor::None));
        assert_eq!(artist["ratings"]["votes"], 3);
        assert_eq!(artist["monitored"], false);
        assert_eq!(artist["monitorNewItems"], "none");
        let mut album = json!({ "title": "Discovery", "artist": { "artistName": "Daft Punk" } });
        fill_album(&mut album, &options(Monitor::All));
        assert_eq!(album["artist"]["addOptions"]["monitor"], "none");
        assert_eq!(album["addOptions"]["searchForNewAlbum"], true);
    }

    #[test]
    fn filters_and_sorts_releases() {
        let release = |guid: &str, protocol: &str, seeders, rejected, approved| IndexerRelease {
            guid: guid.into(), protocol: Some(protocol.into()), seeders: Some(seeders), rejected, approved, ..Default::default()
        };
        let all = [
            release("few", "torrent", 2, false, true), release("many", "torrent", 90, false, true),
            release("bad", "torrent", 500, true, false), release("usenet", "usenet", 0, false, true),
        ];
        let ids = |filter: ReleaseFilter| filter.apply(&all).iter().map(|release| release.guid.clone()).collect::<Vec<_>>();
        assert_eq!(ids(ReleaseFilter::default()), ["many", "few", "usenet"]);
        assert_eq!(ids(ReleaseFilter { min_seeders: 5, ..Default::default() }), ["many", "usenet"]);
        assert_eq!(ids(ReleaseFilter { protocol: ProtocolFilter::Usenet, ..Default::default() }), ["usenet"]);
        assert_eq!(ids(ReleaseFilter { show_rejected: true, sort: ReleaseSort::Seeders, ..Default::default() }), ["bad", "many", "few", "usenet"]);
    }

    #[test]
    fn tolerates_null_lists_and_ids() {
        let album: Album = decode(br#"{"title":"X","foreignAlbumId":"1","images":null,"releases":null,"releaseDate":"2001-03-12T00:00:00Z"}"#).unwrap();
        assert!(!album.in_library() && album.images.is_empty());
    }
}
