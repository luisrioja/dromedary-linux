//! What two devices say to each other.

use crate::player::item::{Item, Source};
use crate::player::queue::Repeat;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

pub const VERSION: u32 = 1;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Kind {
    Computer,
    Phone,
    Tablet,
    Tv,
    /// The lock screen of a phone whose app sleeps: it only controls, and it isn't one more device.
    Remote,
    #[default]
    #[serde(other)]
    Other,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "kebab-case")]
pub enum Message {
    Hello { version: u32, id: String, name: String, #[serde(default)] kind: Kind, #[serde(default)] run: String, #[serde(default)] paired: bool },
    PairRequest { commitment: String },
    PairNonce { nonce: String },
    PairReveal { nonce: String },
    PairAccept,
    PairReject,
    Ping,
    Bye,
    State(State),
    Queue { entries: Vec<Queued>, #[serde(default, skip_serializing_if = "Vec::is_empty")] previous: Vec<WireItem> },
    Play,
    Pause,
    Next,
    Previous,
    Seek { position: f64 },
    Rate { value: f64 },
    Volume { value: f64 },
    Shuffle { on: bool },
    Repeat { mode: Repeat },
    Jump { entry: String },
    Remove { entry: String },
    Move { entry: String, to: String },
    Add { items: Vec<WireItem>, next: bool },
    Load { items: Vec<WireItem>, #[serde(default)] start: usize, #[serde(default)] shuffled: bool, #[serde(default)] position: f64 },
    /// From a newer version.
    #[serde(other)]
    Unknown,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct State {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub entry: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub item: Option<WireItem>,
    pub playing: bool,
    pub buffering: bool,
    pub position: f64,
    pub duration: f64,
    pub rate: f64,
    pub volume: f64,
    pub shuffle: bool,
    pub repeat: Repeat,
}

impl Default for State {
    fn default() -> Self {
        Self {
            entry: None, item: None, playing: false, buffering: false, position: 0.0, duration: 0.0, rate: 1.0, volume: 100.0,
            shuffle: false, repeat: Repeat::Off,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Queued {
    pub entry: String,
    pub item: WireItem,
}

/// Something to play, by the ids that the servers give it. Never URLs: they carry credentials.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WireItem {
    pub source: Source,
    pub id: String,
    pub title: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub subtitle: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub album: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub album_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub artist_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cover: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub podcast: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub duration: Option<f64>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub starred: bool,
}

impl From<&Item> for WireItem {
    fn from(item: &Item) -> Self {
        let (cover, podcast) = if item.is_podcast() { (None, item.cover_id.clone()) } else { (item.cover_id.clone(), None) };
        Self {
            source: item.source,
            id: item.id.clone(),
            title: item.title.clone(),
            subtitle: item.subtitle.clone(),
            album: item.album_title.clone(),
            album_id: item.album_id.clone(),
            artist_id: item.artist_id.clone(),
            cover,
            podcast,
            duration: item.duration,
            starred: item.starred,
        }
    }
}

impl WireItem {
    /// Without URLs, which this device has to make by itself.
    pub fn into_item(self) -> Item {
        Item {
            id: self.id,
            source: self.source,
            title: self.title,
            subtitle: self.subtitle,
            album_title: self.album,
            duration: self.duration,
            album_id: self.album_id,
            artist_id: self.artist_id,
            cover_id: self.podcast.or(self.cover),
            starred: self.starred,
            stream_url: String::new(),
            artwork_url: None,
        }
    }
}

// MARK: Pairing

/// What binds the device that asks to its nonce before it sees the other's.
pub fn commitment(nonce: &[u8]) -> [u8; 32] {
    Sha256::new().chain_update(b"dromedary-pair").chain_update(nonce).finalize().into()
}

/// The number that both screens show.
pub fn code(handshake: &[u8], first: &[u8], second: &[u8]) -> u32 {
    let digest = Sha256::new().chain_update(b"dromedary-code").chain_update(handshake).chain_update(first).chain_update(second).finalize();
    u32::from_be_bytes([digest[0], digest[1], digest[2], digest[3]]) % 1_000_000
}

pub fn show_code(code: u32) -> String {
    format!("{:03} {:03}", code / 1000, code % 1000)
}

pub fn unhex(text: &str) -> Option<Vec<u8>> {
    if !text.is_ascii() || !text.len().is_multiple_of(2) {
        return None;
    }
    (0..text.len()).step_by(2).map(|index| u8::from_str_radix(&text[index..index + 2], 16).ok()).collect()
}
