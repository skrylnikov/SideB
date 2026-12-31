// Album metadata only. Never persist raw API payloads or follow preview links.
use anyhow::{Context, Result, ensure};
use serde_json::Value;
use sideb_sdk::{Credit, Edition, MetadataProvider, Position, Recording, Search};
use tokio::{
    sync::Mutex,
    time::{Duration, Instant, sleep_until},
};

pub enum Source {
    Itunes,
    Deezer,
    Lastfm(String),
}
pub struct Catalog {
    client: reqwest::Client,
    source: Source,
    next: Mutex<Instant>,
}
fn field(v: &Value) -> String {
    v.as_str().unwrap_or_default().trim().to_owned()
}
fn number(v: &Value) -> String {
    v.as_u64().map(|n| n.to_string()).unwrap_or_default()
}
fn id(source: &str, v: &Value) -> String {
    v.as_u64()
        .filter(|n| *n > 0)
        .map(|n| format!("{source}:{n}"))
        .unwrap_or_default()
}
fn items(v: &Value) -> Result<&Vec<Value>> {
    v.as_array().context("missing list")
}
fn itunes(v: &Value) -> Edition {
    Edition {
        genre: field(&v["primaryGenreName"]),
        album: field(&v["collectionName"]),
        album_artist: field(&v["artistName"]),
        album_artist_ids: id("itunes", &v["artistId"]),
        release: id("itunes", &v["collectionId"]),
        date: field(&v["releaseDate"]).chars().take(10).collect(),
        country: field(&v["country"]),
        count: v["trackCount"].as_u64().unwrap_or_default(),
        ..Default::default()
    }
}
fn apple_track(t: &Value) -> Position {
    Position {
        credits: vec![],
        title: field(&t["trackName"]),
        artist: field(&t["artistName"]),
        artist_ids: id("itunes", &t["artistId"]),
        recording: id("itunes", &t["trackId"]),
        disc: number(&t["discNumber"]),
        track: number(&t["trackNumber"]),
        seconds: t["trackTimeMillis"].as_f64().unwrap_or_default() / 1000.,
    }
}
fn deezer(v: &Value) -> Edition {
    Edition {
        genre: field(&v["genres"]["data"][0]["name"]),
        album: field(&v["title"]),
        album_artist: field(&v["artist"]["name"]),
        album_artist_ids: id("deezer", &v["artist"]["id"]),
        release: id("deezer", &v["id"]),
        date: field(&v["release_date"]),
        label: field(&v["label"]),
        count: v["nb_tracks"].as_u64().unwrap_or_default(),
        ..Default::default()
    }
}
fn deezer_track(t: &Value) -> Position {
    let mut credits = vec![];
    for a in std::iter::once(&t["artist"]).chain(t["contributors"].as_array().into_iter().flatten())
    {
        let name = field(&a["name"]);
        let role = field(&a["role"]).to_lowercase();
        if name.is_empty()
            || !matches!(role.as_str(), "" | "main" | "featured" | "featuring")
            || credits
                .iter()
                .any(|c: &Credit| c.name.eq_ignore_ascii_case(&name))
        {
            continue;
        }
        credits.push(Credit {
            name,
            id: id("deezer", &a["id"]),
            featured: role.starts_with("feat"),
        });
    }
    Position {
        credits,
        title: field(&t["title"]),
        artist: field(&t["artist"]["name"]),
        artist_ids: id("deezer", &t["artist"]["id"]),
        recording: id("deezer", &t["id"]),
        disc: number(&t["disk_number"]),
        track: number(&t["track_position"]),
        seconds: t["duration"].as_f64().unwrap_or_default(),
    }
}
fn lastfm_results(v: &Value) -> Result<Vec<Edition>> {
    items(&v["results"]["albummatches"]["album"])?
        .iter()
        .map(lastfm)
        .collect()
}
fn lastfm(v: &Value) -> Result<Edition> {
    let artist = field(&v["artist"]);
    let album = field(&v["name"]);
    ensure!(!artist.is_empty() && !album.is_empty(), "Missing name");
    let release = format!("lastfm:{}", serde_json::to_string(&(&artist, &album))?);
    let mut tracks = vec![];
    if let Some(rows) = v["tracks"]["track"].as_array() {
        for t in rows {
            let track = field(&t["@attr"]["rank"]);
            let title = field(&t["name"]);
            let artist = field(&t["artist"]["name"]);
            let recording = if track.is_empty() {
                String::new()
            } else {
                format!("{release}:{track}")
            };
            tracks.push(Position {
                title,
                artist,
                recording,
                track,
                credits: vec![],
                artist_ids: field(&t["artist"]["mbid"]),
                disc: "1".into(),
                seconds: t["duration"]
                    .as_f64()
                    .or_else(|| field(&t["duration"]).parse().ok())
                    .unwrap_or_default(),
            });
        }
    }
    Ok(Edition {
        album,
        genre: field(&v["tags"]["tag"][0]["name"]),
        album_artist: artist,
        release,
        count: tracks.len() as u64,
        tracks,
        ..Default::default()
    })
}
impl Catalog {
    pub fn new(client: reqwest::Client, source: Source) -> Self {
        Self {
            client,
            source,
            next: Mutex::new(Instant::now()),
        }
    }
    async fn get(&self, url: &str, params: &[(&str, &str)]) -> Result<Value> {
        let mut next = self.next.lock().await;
        sleep_until(*next).await;
        *next = Instant::now()
            + Duration::from_millis(if matches!(self.source, Source::Itunes) {
                3200
            } else {
                1100
            });
        let response = self
            .client
            .get(url)
            .query(params)
            .send()
            .await
            .map_err(reqwest::Error::without_url)?;
        let v: Value = response
            .error_for_status()
            .map_err(reqwest::Error::without_url)?
            .json()
            .await
            .map_err(reqwest::Error::without_url)?;
        Ok(v)
    }
    async fn albums(&self, q: &str, lookup: bool) -> Result<Vec<Edition>> {
        let (artist, album): (String, String) = if lookup {
            Default::default()
        } else {
            serde_json::from_str(q)?
        };
        let term = format!("{artist} {album}");
        match &self.source {
            Source::Itunes if !lookup => {
                let v = self
                    .get(
                        "https://itunes.apple.com/search",
                        &[
                            ("term", term.trim()),
                            ("country", "US"),
                            ("entity", "album"),
                            ("limit", "20"),
                        ],
                    )
                    .await?;
                Ok(items(&v["results"])?.iter().map(itunes).collect())
            }
            Source::Itunes => {
                let key = q
                    .strip_prefix("itunes:")
                    .context("invalid id")?
                    .parse::<u64>()?;
                let v = self
                    .get(
                        "https://itunes.apple.com/lookup",
                        &[
                            ("id", &key.to_string()),
                            ("entity", "song"),
                            ("country", "US"),
                            ("limit", "200"),
                        ],
                    )
                    .await?;
                let rows = items(&v["results"])?;
                let mut e = itunes(rows.first().context("missing album")?);
                ensure!(e.release == q, "release mismatch");
                e.tracks = rows
                    .iter()
                    .filter(|t| t["kind"] == "song" && t["collectionId"] == key)
                    .map(apple_track)
                    .collect();
                Ok(vec![e])
            }
            Source::Deezer if !lookup => {
                let v = self
                    .get(
                        "https://api.deezer.com/search/album",
                        &[("q", term.trim()), ("limit", "20")],
                    )
                    .await?;
                Ok(items(&v["data"])?.iter().map(deezer).collect())
            }
            Source::Deezer => {
                let key = q
                    .strip_prefix("deezer:")
                    .context("invalid id")?
                    .parse::<u64>()?;
                let url = format!("https://api.deezer.com/album/{key}");
                let mut e = deezer(&self.get(&url, &[]).await?);
                ensure!(e.release == q, "release mismatch");
                let v = self
                    .get(&format!("{url}/tracks"), &[("limit", "200")])
                    .await?;
                e.tracks = items(&v["data"])?.iter().map(deezer_track).collect();
                Ok(vec![e])
            }
            Source::Lastfm(key) if !lookup && album.is_empty() => {
                let v = self
                    .get(
                        "https://ws.audioscrobbler.com/2.0/",
                        &[
                            ("method", "album.search"),
                            ("album", artist.as_str()),
                            ("api_key", key),
                            ("format", "json"),
                            ("limit", "20"),
                        ],
                    )
                    .await?;
                lastfm_results(&v)
            }
            Source::Lastfm(key) => {
                let (artist, album) = if lookup {
                    serde_json::from_str(q.strip_prefix("lastfm:").context("invalid id")?)?
                } else {
                    (artist, album)
                };
                let v = self
                    .get(
                        "https://ws.audioscrobbler.com/2.0/",
                        &[
                            ("method", "album.getinfo"),
                            ("artist", &artist),
                            ("album", &album),
                            ("api_key", key),
                            ("format", "json"),
                        ],
                    )
                    .await?;
                if v["error"] == 6 {
                    return Ok(vec![]);
                }
                Ok(vec![lastfm(&v["album"])?])
            }
        }
    }
}
impl MetadataProvider for Catalog {
    fn editions<'a>(&'a self, q: &'a str, lookup: bool) -> Search<'a, Edition> {
        Box::pin(self.albums(q, lookup))
    }
    fn recordings<'a>(&'a self, _: &'a str) -> Search<'a, Recording> {
        Box::pin(async { anyhow::bail!("Album provider") })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    #[test]
    fn music_sources_keep_separate_ids_and_units() {
        let a = apple_track(
            &json!({"trackId":35,"trackTimeMillis":182500,"discNumber":1,"trackNumber":2,"previewUrl":"unused"}),
        );
        let d = deezer_track(
            &json!({"id":35,"duration":182,"disk_number":1,"track_position":2,"preview":"unused"}),
        );
        assert_eq!(a.seconds, 182.5);
        assert_eq!(d.seconds, 182.);
        assert_eq!((a.disc, a.track), (d.disc.clone(), d.track.clone()));
        assert_eq!(a.recording, "itunes:35");
        assert_eq!(d.recording, "deezer:35");
        assert!(!serde_json::to_string(&d).unwrap().contains("unused"));
    }
    #[test]
    fn contributors_keep_roles_and_provider_ids() {
        let t = deezer_track(
            &json!({"artist":{"name":"A","id":1},"contributors":[{"name":"A","id":1,"role":"Main"},{"name":"B","id":2,"role":"Featured"},{"name":"C","role":"Composer"}]}),
        );
        assert_eq!(t.credits.len(), 2);
        assert!(t.credits[1].featured);
        assert_eq!(t.credits[1].id, "deezer:2");
    }
    #[test]
    fn lastfm_search_keeps_the_release_key() {
        let v = json!({"results":{"albummatches":{"album":[{"name":"Дом","artist":"Test"}]}}});
        let albums = lastfm_results(&v).unwrap();
        assert_eq!(albums[0].release, r#"lastfm:["Test","Дом"]"#);
        assert!(albums[0].tracks.is_empty());
        assert!(lastfm_results(&json!({"error":29})).is_err());
    }
    #[test]
    fn lastfm_tags_and_tracks() {
        let e=lastfm(&json!({"artist":"Test","name":"Дом","tags":{"tag":[{"name":"Rock"}]},"tracks":{"track":[{"artist":{"name":"Test","mbid":"mb-id"},"name":"Song","@attr":{"rank":"2"},"duration":"123"}]}})).unwrap();
        assert_eq!(e.genre, "Rock");
        assert_eq!(e.tracks[0].artist_ids, "mb-id");
        assert_eq!(e.tracks[0].seconds, 123.);
        assert_eq!(e.tracks[0].recording, format!("{}:2", e.release));
        assert!(lastfm(&Value::Null).is_err());
    }
}
