use serde_json::Value;
use sideb_sdk::*;
use std::time::Duration;
use tokio::{sync::Mutex, time::Instant};
pub struct MusicBrainz {
    client: reqwest::Client,
    next: Mutex<Instant>,
}
fn retry_delay(attempt: usize, retry_after: Option<&str>) -> (Duration, bool) {
    let minimum = [2, 4, 8].get(attempt).copied();
    let seconds = retry_after
        .and_then(|v| v.parse::<u64>().ok())
        .unwrap_or_default()
        .clamp(minimum.unwrap_or(2), 3600);
    (
        Duration::from_secs(seconds),
        minimum.is_some() && seconds <= 8,
    )
}

#[test]
fn bounded_retries_respect_server_delay() {
    for (attempt, seconds) in [2, 4, 8].into_iter().enumerate() {
        assert_eq!(
            retry_delay(attempt, Some("1")),
            (Duration::from_secs(seconds), true)
        );
    }
    assert_eq!(retry_delay(0, Some("60")), (Duration::from_secs(60), false));
    assert!(!retry_delay(3, None).1);
}

impl MusicBrainz {
    pub fn new(client: reqwest::Client) -> Self {
        Self {
            client,
            next: Mutex::new(Instant::now()),
        }
    }
    async fn request(&self, path: &str, params: &[(&str, &str)]) -> anyhow::Result<Value> {
        let mut next = self.next.lock().await;
        let mut attempt = 0;
        let data: Value = loop {
            tokio::time::sleep_until(*next).await;
            *next = Instant::now() + Duration::from_millis(1100);
            let response = self
                .client
                .get(format!("https://musicbrainz.org/ws/2/{path}"))
                .query(params)
                .query(&[("fmt", "json")])
                .send()
                .await?;
            if matches!(response.status().as_u16(), 429 | 503) {
                let (delay, retry) = retry_delay(
                    attempt,
                    response
                        .headers()
                        .get("retry-after")
                        .and_then(|v| v.to_str().ok()),
                );
                *next = Instant::now() + delay;
                if retry {
                    attempt += 1;
                    continue;
                }
            }
            break response.error_for_status()?.json().await?;
        };
        drop(next);
        Ok(data)
    }
}
impl MetadataProvider for MusicBrainz {
    fn editions<'a>(&'a self, q: &'a str, lookup: bool) -> Search<'a, Edition> {
        Box::pin(async move {
            if lookup {
                let data = self
                    .request(
                        &format!("release/{q}"),
                        &[("inc", "artist-credits+recordings+release-groups+labels")],
                    )
                    .await?;
                anyhow::ensure!(data["id"] == q, "Unexpected release");
                Ok(vec![edition(&data)])
            } else {
                let data = self
                    .request("release", &[("query", q), ("limit", "20")])
                    .await?;
                Ok(data["releases"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .map(edition)
                    .collect())
            }
        })
    }
    fn recordings<'a>(&'a self, q: &'a str) -> Search<'a, Recording> {
        Box::pin(async move {
            let data = self
                .request("recording", &[("query", q), ("limit", "12")])
                .await?;
            Ok(parse(&data))
        })
    }
}
fn parse(data: &Value) -> Vec<Recording> {
    let mut results = vec![];
    for r in data["recordings"].as_array().into_iter().flatten() {
        let (artist, _) = credit(r);
        for album in r["releases"].as_array().into_iter().flatten().take(4) {
            let field = |v: &Value| v.as_str().unwrap_or_default().to_owned();
            results.push(Recording {
                credits: participants(r),
                provider: "musicbrainz",
                recording: field(&r["id"]),
                release: field(&album["id"]),
                title: field(&r["title"]),
                artist: artist.clone(),
                album: field(&album["title"]),
                date: field(&album["date"]),
            });
        }
    }

    results
}
#[test]
fn recording_with_multiple_artists() {
    let items = parse(
        &serde_json::json!({"recordings":[{"id":"rec","title":"Test","artist-credit":[{"name":"A","joinphrase":" & "},{"name":"B"}],"releases":[{"id":"one","title":"First"},{"id":"two","title":"Second"}]}]}),
    );
    assert_eq!(items.len(), 2);
    assert_eq!(items[0].credits.len(), 2);
    let c = participants(
        &serde_json::json!({"artist-credit":[{"name":"X","joinphrase":" feat. "},{"artist":{"name":"Y","id":"abc"}}]}),
    );
    assert!(c[1].featured);
    assert_eq!(c[1].id, "abc");
    assert_eq!(items[0].artist, "A & B");
    assert_eq!(items[1].release, "two");
    assert_eq!(items[1].recording, "rec");
}
fn field(v: &Value) -> String {
    v.as_str().unwrap_or_default().into()
}
fn participants(source: &Value) -> Vec<Credit> {
    let mut featured = false;
    source["artist-credit"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|c| {
            let credit = Credit {
                name: c["name"]
                    .as_str()
                    .or_else(|| c["artist"]["name"].as_str())
                    .unwrap_or_default()
                    .into(),
                id: field(&c["artist"]["id"]),
                featured,
            };
            featured |= c["joinphrase"]
                .as_str()
                .unwrap_or_default()
                .split(|c: char| !c.is_alphabetic())
                .any(|s| matches!(s.to_ascii_lowercase().as_str(), "feat" | "ft" | "featuring"));
            credit
        })
        .collect()
}
fn credit(v: &Value) -> (String, String) {
    let mut name = String::new();
    let mut ids = vec![];
    for c in v["artist-credit"].as_array().into_iter().flatten() {
        name.push_str(
            c["name"]
                .as_str()
                .unwrap_or_else(|| c["artist"]["name"].as_str().unwrap_or_default()),
        );
        name.push_str(&field(&c["joinphrase"]));
        if let Some(id) = c["artist"]["id"].as_str() {
            ids.push(id)
        }
    }
    (name, ids.join(","))
}
pub fn edition(r: &Value) -> Edition {
    let (album_artist, album_artist_ids) = credit(r);
    let mut tracks = vec![];
    for m in r["media"].as_array().into_iter().flatten() {
        for t in m["tracks"].as_array().into_iter().flatten() {
            let rec = &t["recording"];
            let source = if t["artist-credit"].is_array() {
                t
            } else if rec["artist-credit"].is_array() {
                rec
            } else {
                r
            };
            let (artist, artist_ids) = credit(source);
            let credits = participants(source);
            tracks.push(Position {
                credits,
                title: t["title"]
                    .as_str()
                    .unwrap_or_else(|| rec["title"].as_str().unwrap_or_default())
                    .into(),
                artist,
                artist_ids,
                recording: field(&rec["id"]),
                disc: m["position"].as_u64().unwrap_or(1).to_string(),
                track: t["position"].as_u64().unwrap_or_default().to_string(),
                seconds: t["length"]
                    .as_f64()
                    .or_else(|| rec["length"].as_f64())
                    .unwrap_or_default()
                    / 1000.,
            });
        }
    }
    Edition {
        genre: String::new(),
        release: field(&r["id"]),
        album: field(&r["title"]),
        date: field(&r["date"]),
        country: field(&r["country"]),
        label: field(&r["label-info"][0]["label"]["name"]),
        count: r["track-count"].as_u64().unwrap_or(tracks.len() as u64),
        tracks,
        album_artist,
        album_artist_ids,
        release_group: field(&r["release-group"]["id"]),
    }
}

#[test]
fn compilation() {
    let e = edition(
        &serde_json::json!({"artist-credit":[{"name":"Various Artists"}],"media":[{"position":2,"tracks":[{"position":3,"recording":{"title":"Silence","length":25000,"artist-credit":[{"artist":{"name":"Test","id":"abc"}}]}}]}]}),
    );
    assert_eq!(e.album_artist, "Various Artists");
    assert_eq!(e.tracks[0].artist_ids, "abc");
    assert_eq!(e.tracks[0].disc, "2");
    assert_eq!(e.tracks[0].seconds, 25.);
}

// The registry client has automatic redirects disabled. The archive sends
// thumbnails to its own CDN, so validate every hop before following it.
pub struct CoverArchive(pub reqwest::Client);
impl ArtworkProvider for CoverArchive {
    fn front<'a>(&'a self, release: &'a str) -> Lookup<'a, Option<Vec<u8>>> {
        Box::pin(async move {
            let mut url = reqwest::Url::parse(&format!(
                "https://coverartarchive.org/release/{release}/front-500"
            ))?;
            for _ in 0..5 {
                let host = url.host_str().unwrap_or_default();
                anyhow::ensure!(
                    url.scheme() == "https"
                        && url.port().is_none()
                        && (host == "coverartarchive.org"
                            || host == "archive.org"
                            || host.ends_with(".archive.org")),
                    "Unexpected artwork URL"
                );
                let mut response = self.0.get(url.clone()).send().await?;
                if response.status() == 404 {
                    return Ok(None);
                }
                if response.status().is_redirection() {
                    let location = response
                        .headers()
                        .get("location")
                        .ok_or_else(|| anyhow::anyhow!("Missing redirect"))?;
                    url = url.join(location.to_str()?)?;
                    continue;
                }
                response.error_for_status_ref()?;
                let mut bytes = Vec::new();
                while let Some(chunk) = response.chunk().await? {
                    anyhow::ensure!(
                        bytes.len() + chunk.len() <= 3 * 1024 * 1024,
                        "Cover too large"
                    );
                    bytes.extend_from_slice(&chunk);
                }
                anyhow::ensure!(
                    bytes.starts_with(&[255, 216, 255]),
                    "Unexpected cover format"
                );
                return Ok(Some(bytes));
            }
            anyhow::bail!("Too many redirects")
        })
    }
}
