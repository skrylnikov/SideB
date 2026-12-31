use serde::Serialize;
use std::pin::Pin;

pub type Search<'a, T> = Pin<Box<dyn Future<Output = anyhow::Result<Vec<T>>> + Send + 'a>>;
pub type Lookup<'a, T> = Pin<Box<dyn Future<Output = anyhow::Result<T>> + Send + 'a>>;

#[derive(Serialize)]
pub struct Recording {
    pub credits: Vec<Credit>,
    pub provider: &'static str,
    pub recording: String,
    pub release: String,
    pub title: String,
    pub artist: String,
    pub album: String,
    pub date: String,
}
#[derive(Serialize, serde::Deserialize)]
pub struct Topic {
    pub id: u64,
    pub title: String,
    pub url: String,
    pub size: Option<String>,
    pub seeds: Option<u64>,
    pub peers: Option<u64>,
    pub artist: Option<String>,
    pub album: Option<String>,
    pub year: Option<String>,
    pub format: Option<String>,
    pub quality: Option<String>,
}
#[derive(Serialize, serde::Deserialize)]
pub struct TopicDetails {
    pub id: u64,
    pub title: String,
    pub url: String,
    pub artist: Option<String>,
    pub album: Option<String>,
    pub year: Option<String>,
    pub genre: Option<String>,
    pub country: Option<String>,
    pub duration: Option<String>,
    pub label: Option<String>,
    pub format: Option<String>,
    pub quality: Option<String>,
    pub tracks: Vec<String>,
    pub magnet: Option<String>,
}
#[derive(Serialize, serde::Deserialize, Default)]
pub struct Edition {
    #[serde(default)]
    pub genre: String,
    pub release: String,
    pub album: String,
    pub date: String,
    pub country: String,
    pub label: String,
    pub count: u64,
    pub tracks: Vec<Position>,
    #[serde(rename = "albumArtist")]
    pub album_artist: String,
    #[serde(rename = "albumArtistIds")]
    pub album_artist_ids: String,
    #[serde(rename = "releaseGroup")]
    pub release_group: String,
}
#[derive(Serialize, serde::Deserialize)]
pub struct Credit {
    pub name: String,
    #[serde(default)]
    pub id: String,
    #[serde(default)]
    pub featured: bool,
}
#[derive(Serialize, serde::Deserialize)]
pub struct Position {
    #[serde(default)]
    pub credits: Vec<Credit>,
    pub title: String,
    pub artist: String,
    #[serde(rename = "artistIds")]
    pub artist_ids: String,
    pub recording: String,
    pub disc: String,
    pub track: String,
    pub seconds: f64,
}
pub trait MetadataProvider: Send + Sync {
    fn editions<'a>(&'a self, query: &'a str, lookup: bool) -> Search<'a, Edition>;
    fn recordings<'a>(&'a self, q: &'a str) -> Search<'a, Recording>;
}
pub trait TrackerProvider: Send + Sync {
    fn torrents<'a>(&'a self, q: &'a str) -> Search<'a, Topic>;
    fn topic<'a>(&'a self, id: u64) -> Lookup<'a, TopicDetails>;
}

pub trait ArtworkProvider: Send + Sync {
    fn front<'a>(&'a self, release: &'a str) -> Lookup<'a, Option<Vec<u8>>>;
}
