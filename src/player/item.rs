use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Source {
    Song,
    Radio,
    Podcast,
}

/// Anything the player can play: a Navidrome song, a radio station, or a podcast episode.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Item {
    /// Navidrome song or station id, or Audiobookshelf episode id.
    pub id: String,
    pub source: Source,
    pub title: String,
    pub subtitle: String,
    pub album_title: Option<String>,
    pub duration: Option<f64>,
    pub album_id: Option<String>,
    pub artist_id: Option<String>,
    /// Navidrome cover id, or the Audiobookshelf library item for podcasts.
    pub cover_id: Option<String>,
    pub starred: bool,
    /// Media and artwork URLs carry credentials: they are rebuilt when a session is restored, never saved.
    #[serde(skip)]
    pub stream_url: String,
    #[serde(skip)]
    pub artwork_url: Option<String>,
}

impl Item {
    pub fn is_live(&self) -> bool {
        self.source == Source::Radio
    }

    pub fn is_podcast(&self) -> bool {
        self.source == Source::Podcast
    }
}
