//! Navidrome client speaking the Subsonic/OpenSubsonic REST API (JSON).

use crate::core::config::Server;
use crate::core::http::{Date, Error, Http, Result, decode, fetch, null_default, post_form};
use gtk::glib;
use md5::{Digest, Md5};
use reqwest::Url;
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use serde_json::value::RawValue;
use std::collections::HashMap;
use std::sync::Arc;

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Song {
    pub id: String,
    pub title: String,
    pub album: Option<String>,
    pub album_id: Option<String>,
    pub artist: Option<String>,
    pub artist_id: Option<String>,
    pub track: Option<u32>,
    pub disc_number: Option<u32>,
    pub cover_art: Option<String>,
    pub duration: Option<u32>,
    pub suffix: Option<String>,
    pub size: Option<i64>,
    pub starred: Date,
}

impl Song {
    pub fn cover(&self) -> Option<&str> {
        self.cover_art.as_deref().or(self.album_id.as_deref())
    }
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Album {
    pub id: String,
    pub name: String,
    pub artist: Option<String>,
    pub artist_id: Option<String>,
    pub cover_art: Option<String>,
    pub song_count: Option<u32>,
    pub duration: Option<u32>,
    pub year: Option<u32>,
    pub genre: Option<String>,
    pub created: Date,
    #[serde(rename = "song", deserialize_with = "null_default", skip_serializing_if = "Vec::is_empty")]
    pub songs: Vec<Song>,
}

impl Album {
    pub fn cover(&self) -> &str {
        self.cover_art.as_deref().unwrap_or(&self.id)
    }
}

#[derive(Clone, Debug, Default, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Artist {
    pub id: String,
    pub name: String,
    pub cover_art: Option<String>,
    #[serde(rename = "album", deserialize_with = "null_default")]
    pub albums: Vec<Album>,
}

impl Artist {
    pub fn cover(&self) -> &str {
        self.cover_art.as_deref().unwrap_or(&self.id)
    }
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Playlist {
    pub id: String,
    pub name: String,
    pub comment: Option<String>,
    pub owner: Option<String>,
    pub song_count: Option<u32>,
    pub duration: Option<u32>,
    pub cover_art: Option<String>,
    #[serde(rename = "entry", deserialize_with = "null_default", skip_serializing_if = "Vec::is_empty")]
    pub songs: Vec<Song>,
}

impl Playlist {
    pub fn cover(&self) -> &str {
        self.cover_art.as_deref().unwrap_or(&self.id)
    }
}

#[derive(Clone, Debug, Default, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Genre {
    pub value: String,
    pub song_count: Option<u32>,
    pub album_count: Option<u32>,
}

#[derive(Clone, Debug, Default, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Station {
    pub id: String,
    pub name: String,
    pub stream_url: String,
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(default)]
pub struct SearchResult {
    #[serde(rename = "artist", deserialize_with = "null_default")]
    pub artists: Vec<Artist>,
    #[serde(rename = "album", deserialize_with = "null_default")]
    pub albums: Vec<Album>,
    #[serde(rename = "song", deserialize_with = "null_default")]
    pub songs: Vec<Song>,
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(default)]
pub struct Lyrics {
    pub synced: bool,
    #[serde(rename = "line", deserialize_with = "null_default")]
    pub lines: Vec<LyricLine>,
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(default)]
pub struct LyricLine {
    /// Milliseconds.
    pub start: Option<i64>,
    pub value: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AlbumList {
    Random,
    Newest,
    Frequent,
    Recent,
    Starred,
    Alphabetical,
}

impl AlbumList {
    fn id(self) -> &'static str {
        match self {
            AlbumList::Random => "random",
            AlbumList::Newest => "newest",
            AlbumList::Frequent => "frequent",
            AlbumList::Recent => "recent",
            AlbumList::Starred => "starred",
            AlbumList::Alphabetical => "alphabeticalByName",
        }
    }
}

#[derive(Clone)]
pub struct Subsonic(Arc<Inner>);

struct Inner {
    http: Http,
    username: String,
    password: String,
}

const API_VERSION: &str = "1.16.1";
pub const CLIENT_NAME: &str = "Dromedary";

/// What a device of the account is playing.
#[derive(Clone, Debug, Default, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct NowPlaying {
    pub username: String,
    /// The client name it introduced itself with.
    pub player_name: String,
    pub state: String,
    /// Navidrome moves it on by itself.
    pub position_ms: f64,
    /// Since its last report.
    pub minutes_ago: u32,
    #[serde(flatten)]
    pub song: Song,
}

/// The account's saved queue. There is one, whatever the number of devices.
#[derive(Clone, Debug, Default, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct PlayQueue {
    pub current_index: usize,
    /// Client name of the device that saved it.
    pub changed_by: String,
    #[serde(rename = "entry", deserialize_with = "null_default")]
    pub songs: Vec<Song>,
}

fn token(password: &str, salt: &str) -> String {
    hex(&Md5::digest(format!("{password}{salt}")))
}

pub fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}

impl Subsonic {
    pub fn new(server: &Server, password: &str) -> Option<Self> {
        if server.username.is_empty() {
            return None;
        }
        Some(Self(Arc::new(Inner { http: Http::new(server.base_url()?), username: server.username.clone(), password: password.into() })))
    }

    /// Tells one account's cached data from another's.
    pub fn account(&self) -> String {
        format!("{}@{}", self.0.username, self.0.http.url("", &[]).map(String::from).unwrap_or_default())
    }

    pub fn username(&self) -> &str {
        &self.0.username
    }

    fn url(&self, endpoint: &str, params: &[(&str, &str)], salt: &str) -> Result<Url> {
        self.url_as(CLIENT_NAME, endpoint, params, salt)
    }

    fn url_as(&self, client: &str, endpoint: &str, params: &[(&str, &str)], salt: &str) -> Result<Url> {
        let token = token(&self.0.password, salt);
        let mut query = vec![("u", self.0.username.as_str()), ("t", &token), ("s", salt), ("v", API_VERSION), ("c", client), ("f", "json")];
        query.extend_from_slice(params);
        self.0.http.url(&format!("/rest/{endpoint}"), &query)
    }

    /// Calls an endpoint and pulls the payload out of `key`; `None` when the server leaves it out.
    async fn call<T: DeserializeOwned>(&self, endpoint: &str, params: &[(&str, &str)], key: &str) -> Result<Option<T>> {
        parse(&fetch(self.url(endpoint, params, &salt())?).await?, key)
    }

    async fn list<T: DeserializeOwned>(&self, endpoint: &str, params: &[(&str, &str)], key: &str, child: &str) -> Result<Vec<T>> {
        let mut fields: HashMap<String, serde_json::Value> = self.call(endpoint, params, key).await?.unwrap_or_default();
        match fields.remove(child) {
            Some(value) => serde_json::from_value(value).map_err(|error| Error::Decoding(error.to_string())),
            None => Ok(Vec::new()),
        }
    }

    pub async fn ping(&self) -> Result<()> {
        self.call::<serde_json::Value>("ping", &[], "").await.map(drop)
    }

    // MARK: Browsing

    pub async fn albums(&self, list: AlbumList, size: u32) -> Result<Vec<Album>> {
        self.list("getAlbumList2", &[("type", list.id()), ("size", &size.to_string())], "albumList2", "album").await
    }

    pub async fn albums_by_genre(&self, genre: &str, size: u32) -> Result<Vec<Album>> {
        self.list("getAlbumList2", &[("type", "byGenre"), ("genre", genre), ("size", &size.to_string())], "albumList2", "album").await
    }

    pub async fn album(&self, id: &str) -> Result<Album> {
        self.call("getAlbum", &[("id", id)], "album").await?.ok_or_else(|| Error::Decoding("album".into()))
    }

    pub async fn artists(&self) -> Result<Vec<Artist>> {
        #[derive(Deserialize)]
        struct Index {
            #[serde(default, deserialize_with = "null_default")]
            artist: Vec<Artist>,
        }
        let indexes: Vec<Index> = self.list("getArtists", &[], "artists", "index").await?;
        Ok(indexes.into_iter().flat_map(|index| index.artist).collect())
    }

    pub async fn artist(&self, id: &str) -> Result<Artist> {
        self.call("getArtist", &[("id", id)], "artist").await?.ok_or_else(|| Error::Decoding("artist".into()))
    }

    pub async fn top_songs(&self, artist: &str, count: u32) -> Result<Vec<Song>> {
        self.list("getTopSongs", &[("artist", artist), ("count", &count.to_string())], "topSongs", "song").await
    }

    pub async fn random_songs(&self, size: u32) -> Result<Vec<Song>> {
        self.list("getRandomSongs", &[("size", &size.to_string())], "randomSongs", "song").await
    }

    pub async fn songs_by_genre(&self, genre: &str, count: u32) -> Result<Vec<Song>> {
        self.list("getSongsByGenre", &[("genre", genre), ("count", &count.to_string())], "songsByGenre", "song").await
    }

    /// Most songs first.
    pub async fn genres(&self) -> Result<Vec<Genre>> {
        let mut genres: Vec<Genre> = self.list("getGenres", &[], "genres", "genre").await?;
        genres.sort_by_key(|genre| std::cmp::Reverse(genre.song_count));
        Ok(genres)
    }

    pub async fn playlists(&self) -> Result<Vec<Playlist>> {
        self.list("getPlaylists", &[], "playlists", "playlist").await
    }

    pub async fn playlist(&self, id: &str) -> Result<Playlist> {
        self.call("getPlaylist", &[("id", id)], "playlist").await?.ok_or_else(|| Error::Decoding("playlist".into()))
    }

    pub async fn starred(&self) -> Result<SearchResult> {
        Ok(self.call("getStarred2", &[], "starred2").await?.unwrap_or_default())
    }

    pub async fn search(&self, query: &str) -> Result<SearchResult> {
        let params = [("query", query), ("artistCount", "10"), ("albumCount", "20"), ("songCount", "40")];
        Ok(self.call("search3", &params, "searchResult3").await?.unwrap_or_default())
    }

    /// Every song in the library, paging through `search3` with an empty query (Navidrome supports this).
    pub async fn all_songs(&self, page_size: u32, offset: usize) -> Result<Vec<Song>> {
        let params = [
            ("query", ""), ("artistCount", "0"), ("albumCount", "0"),
            ("songCount", &page_size.to_string()), ("songOffset", &offset.to_string()),
        ];
        Ok(self.call::<SearchResult>("search3", &params, "searchResult3").await?.unwrap_or_default().songs)
    }

    pub async fn stations(&self) -> Result<Vec<Station>> {
        self.list("getInternetRadioStations", &[], "internetRadioStations", "internetRadioStation").await
    }

    /// Prefers synced lyrics.
    pub async fn lyrics(&self, song: &str) -> Result<Option<Lyrics>> {
        let mut all: Vec<Lyrics> = self.list("getLyricsBySongId", &[("id", song)], "lyricsList", "structuredLyrics").await?;
        if all.is_empty() {
            return Ok(None);
        }
        let index = all.iter().position(|lyrics| lyrics.synced).unwrap_or(0);
        Ok(Some(all.swap_remove(index)))
    }

    // MARK: Annotation

    /// `parameter` is what the id refers to: "id" for songs, "albumId" for albums.
    pub async fn set_starred(&self, starred: bool, parameter: &str, id: &str) -> Result<()> {
        self.call::<serde_json::Value>(if starred { "star" } else { "unstar" }, &[(parameter, id)], "").await.map(drop)
    }

    /// `client` is the name of this device, or the app's.
    pub async fn scrobble(&self, client: &str, song: &str, submission: bool) -> Result<()> {
        let submission = if submission { "true" } else { "false" };
        let url = self.url_as(client, "scrobble", &[("id", song), ("submission", submission)], &salt())?;
        parse::<serde_json::Value>(&fetch(url).await?, "").map(drop)
    }

    // MARK: Devices (docs/devices.md)

    async fn send_as(&self, client: &str, endpoint: &str, params: &[(&str, &str)]) -> Result<()> {
        let data = post_form(self.url_as(client, endpoint, params, &salt())?).await?;
        parse::<serde_json::Value>(&data, "").map(drop)
    }

    /// Whether the server can tell devices apart and keep their queue.
    pub async fn supports_devices(&self) -> Result<bool> {
        #[derive(Deserialize)]
        struct Extension {
            name: String,
        }
        let extensions: Vec<Extension> = self.call("getOpenSubsonicExtensions", &[], "openSubsonicExtensions").await?.unwrap_or_default();
        Ok(["playbackReport", "indexBasedQueue"].iter().all(|needed| extensions.iter().any(|extension| extension.name == *needed)))
    }

    pub async fn report_playback(&self, client: &str, song: &str, state: &str, position: f64, rate: f64) -> Result<()> {
        let (position, rate) = (((position * 1000.0).max(0.0) as u64).to_string(), rate.to_string());
        let params = [
            ("mediaId", song), ("mediaType", "song"), ("positionMs", &position), ("playbackRate", &rate), ("state", state),
            // The app counts plays itself.
            ("ignoreScrobble", "true"),
        ];
        self.send_as(client, "reportPlayback", &params).await
    }

    pub async fn save_play_queue(&self, client: &str, songs: &[String], current: usize, position: f64) -> Result<()> {
        let (current, position) = (current.to_string(), ((position * 1000.0).max(0.0) as u64).to_string());
        let mut params = vec![("currentIndex", current.as_str()), ("position", &position)];
        params.extend(songs.iter().map(|id| ("id", id.as_str())));
        self.send_as(client, "savePlayQueueByIndex", &params).await
    }

    pub async fn play_queue(&self) -> Result<PlayQueue> {
        Ok(self.call("getPlayQueueByIndex", &[], "playQueueByIndex").await?.unwrap_or_default())
    }

    /// Of every account in the server.
    pub async fn now_playing(&self) -> Result<Vec<NowPlaying>> {
        self.list("getNowPlaying", &[], "nowPlaying", "entry").await
    }

    // MARK: Media URLs

    pub fn stream_url(&self, song: &str, max_bit_rate: u32) -> Option<String> {
        let rate = max_bit_rate.to_string();
        let mut params = vec![("id", song)];
        if max_bit_rate > 0 {
            params.push(("maxBitRate", &rate));
        }
        self.url("stream", &params, &salt()).ok().map(String::from)
    }

    pub fn download_url(&self, song: &str) -> Option<Url> {
        self.url("download", &[("id", song)], &salt()).ok()
    }

    /// Uses a fixed salt so the URL is stable and the image cache can hit.
    pub fn cover_url(&self, id: &str, size: u32) -> Option<String> {
        self.url("getCoverArt", &[("id", id), ("size", &size.to_string())], "dromedary").ok().map(String::from)
    }
}

fn salt() -> String {
    glib::uuid_string_random().replace('-', "")[..12].to_owned()
}

/// Decodes `subsonic-response`, surfacing API errors, and pulls out the payload under `key`.
fn parse<T: DeserializeOwned>(data: &[u8], key: &str) -> Result<Option<T>> {
    #[derive(Deserialize)]
    struct Envelope<T> {
        #[serde(rename = "subsonic-response")]
        response: T,
    }
    #[derive(Deserialize)]
    struct Status {
        status: String,
        error: Option<ApiError>,
    }
    #[derive(Deserialize)]
    struct ApiError {
        code: i64,
        message: Option<String>,
    }
    let status = decode::<Envelope<Status>>(data)?.response;
    if status.status != "ok" {
        let (code, message) = status.error.map_or((0, None), |error| (error.code, error.message));
        return Err(Error::Subsonic(code, message));
    }
    // Raw values avoid building a generic tree for the (possibly huge) payload.
    let envelope: Envelope<HashMap<String, &RawValue>> =
        serde_json::from_slice(data).map_err(|error| Error::Decoding(error.to_string()))?;
    envelope.response.get(key).map(|payload| decode(payload.get().as_bytes())).transpose()
}

#[cfg(test)]
mod tests {
    use super::*;

    const FIXTURES: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/fixtures/");

    #[test]
    fn token_matches_the_subsonic_documentation() {
        assert_eq!(token("sesame", "c19b2d"), "26719a1196d2a940705a59634eb18eab");
    }

    #[test]
    fn decodes_the_same_album_fixture_as_the_swift_app() {
        let data = std::fs::read(format!("{FIXTURES}getAlbum.json")).unwrap();
        let album: Album = parse(&data, "album").unwrap().unwrap();
        assert!(!album.id.is_empty() && !album.songs.is_empty());
        assert!(album.songs.iter().all(|song| !song.id.is_empty() && !song.title.is_empty()));
    }

    #[test]
    fn surfaces_api_errors() {
        let data = std::fs::read(format!("{FIXTURES}error.json")).unwrap();
        assert!(matches!(parse::<Album>(&data, "album"), Err(Error::Subsonic(40, Some(_)))));
    }

    #[test]
    fn cover_urls_are_stable_and_stream_urls_are_not() {
        let server = Server { url: "http://x:4533".into(), username: "u".into() };
        let client = Subsonic::new(&server, "p").unwrap();
        assert_eq!(client.cover_url("a", 400), client.cover_url("a", 400));
        assert_ne!(client.stream_url("a", 0), client.stream_url("a", 0));
        assert!(client.stream_url("a", 320).unwrap().contains("maxBitRate=320"));
        assert!(!client.stream_url("a", 0).unwrap().contains("maxBitRate"));
    }
}
