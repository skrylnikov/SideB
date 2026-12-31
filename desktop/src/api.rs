use reqwest::{
    Url,
    blocking::Client,
    header::{COOKIE, SET_COOKIE},
    redirect::Policy,
};
use serde::{Deserialize, Serialize};
use serde_json::json;
use std::collections::HashMap;
use std::time::Duration;
use std::time::SystemTime;

#[derive(Deserialize, Serialize, Clone)]
#[serde(rename_all = "camelCase")]
pub struct Track {
    pub mesh_version: Option<String>,
    pub revision: Option<i64>,
    #[serde(skip_serializing)]
    pub local_file: Option<std::path::PathBuf>,
    pub format: String,
    pub recording: Option<String>,
    pub release: Option<String>,
    pub album_artist: Option<String>,
    pub album_key: Option<String>,
    pub original_album: Option<String>,
    pub group_artist: Option<String>,
    pub added: Option<i64>,
    pub cover: Option<bool>,
    pub artwork_hash: Option<String>,
    pub cover_hue: Option<f32>,
    pub genre: Option<String>,
    pub date: Option<String>,
    pub energy: Option<f64>,
    pub disc: Option<String>,
    pub track: Option<String>,
    pub artists: Option<Vec<Artist>>,
    pub id: String,
    pub title: String,
    pub artist: String,
    pub album: String,
    pub duration: f64,
}
#[derive(Deserialize)]
struct Catalog {
    scan: Option<String>,
    tracks: Vec<Track>,
}
#[derive(Deserialize, Serialize, Clone)]
pub struct Artist {
    pub role: Option<String>,
    #[serde(default)]
    pub key: String,
    pub name: String,
}
// Network offers have no library artist or edition IDs.
pub const MESH_GROUP: &str = "\0siftmesh:";
impl Track {
    pub fn cover_key(&self) -> &str {
        self.artwork_hash.as_deref().unwrap_or(&self.id)
    }
    pub fn row_key(&self) -> String {
        format!("row:{}", self.cover_key())
    }
    pub fn key(&self) -> &str {
        self.recording
            .as_deref()
            .filter(|v| !v.is_empty())
            .unwrap_or(&self.id)
    }
    pub fn owner(&self) -> &str {
        self.group_artist
            .as_deref()
            .filter(|v| !v.is_empty())
            .or(self.album_artist.as_deref())
            .filter(|v| !v.is_empty())
            .unwrap_or(&self.artist)
    }
    pub fn album_key(&self) -> String {
        if self.mesh_version.is_some() {
            return format!(
                "{MESH_GROUP}{}\u{1f}{}\u{1f}{}",
                self.owner().trim().to_lowercase(),
                self.album.trim().to_lowercase(),
                self.date
                    .as_deref()
                    .unwrap_or_default()
                    .get(..4)
                    .unwrap_or_default()
            );
        }
        self.album_key
            .as_ref()
            .filter(|v| !v.is_empty())
            .or(self.release.as_ref())
            .filter(|v| !v.is_empty())
            .cloned()
            .unwrap_or_else(|| format!("{}\u{1f}{}", self.owner(), self.album))
    }
    pub fn credits(&self) -> Vec<(String, &str)> {
        if self.mesh_version.is_some() {
            return vec![(
                format!("{MESH_GROUP}{}", self.artist.trim().to_lowercase()),
                &self.artist,
            )];
        }
        if let Some(artists) = &self.artists
            && !artists.is_empty()
        {
            artists
                .iter()
                .map(|a| {
                    let key = if a.key.is_empty() {
                        a.name.to_lowercase()
                    } else {
                        a.key.clone()
                    };
                    (key, a.name.as_str())
                })
                .collect()
        } else {
            vec![(self.artist.to_lowercase(), &self.artist)]
        }
    }
}
use sideb_recommendations::Profile;
#[derive(Deserialize)]
struct Listener {
    profile: Profile,
}
#[derive(Deserialize, Serialize)]
pub struct Playlist {
    pub id: i64,
    pub version: i64,
    pub name: String,
    content: Content,
}
#[derive(Deserialize, Serialize)]
struct Content {
    items: Vec<Entry>,
    rules: Option<Rules>,
}
#[derive(Deserialize, Serialize)]
struct Entry {
    id: String,
    recording: Option<String>,
    #[serde(flatten)]
    extra: serde_json::Map<String, serde_json::Value>,
}
#[derive(Deserialize, Serialize)]
struct Rules {
    genre: String,
    from: Option<u16>,
    to: Option<u16>,
    low: Option<u8>,
    high: Option<u8>,
    plays: Option<u64>,
    days: Option<u32>,
    liked: bool,
}
impl Playlist {
    pub fn manual(&self) -> bool {
        self.content.rules.is_none()
    }
    pub fn original_slot(&self, s: &Session, n: usize) -> Option<usize> {
        self.resolved_entries(s).get(n).map(|p| p.0)
    }
    pub fn resolve(&self, s: &Session) -> Vec<usize> {
        if let Some(r) = &self.content.rules {
            let now = SystemTime::now()
                .duration_since(SystemTime::UNIX_EPOCH)
                .unwrap_or_default()
                .as_millis() as u64;
            let genre = r.genre.to_lowercase();
            return s
                .tracks
                .iter()
                .enumerate()
                .filter(|(_, t)| {
                    if t.mesh_version.is_some() {
                        return false;
                    }
                    let taste = s.profile.taste.get(t.key());
                    let year = t
                        .date
                        .as_deref()
                        .and_then(|d| d.get(..4)?.parse::<u16>().ok());
                    (!r.liked || s.liked(t))
                        && taste.map_or(0, |v| v.plays) >= r.plays.unwrap_or_default()
                        && r.days.is_none_or(|d| {
                            d == 0
                                || taste.and_then(|v| v.last_heard).is_some_and(|last| {
                                    now.saturating_sub(last) >= u64::from(d) * 86400000
                                })
                        })
                        && r.from.is_none_or(|v| year.is_some_and(|y| y >= v))
                        && r.to.is_none_or(|v| year.is_some_and(|y| y <= v))
                        && r.low
                            .is_none_or(|v| t.energy.is_some_and(|e| e * 100. >= v as f64))
                        && r.high
                            .is_none_or(|v| t.energy.is_some_and(|e| e * 100. <= v as f64))
                        && (genre.is_empty()
                            || t.genre
                                .as_deref()
                                .unwrap_or_default()
                                .to_lowercase()
                                .contains(&genre))
                })
                .map(|(i, _)| i)
                .collect();
        }
        self.resolved_entries(s).into_iter().map(|p| p.1).collect()
    }
    fn resolved_entries(&self, s: &Session) -> Vec<(usize, usize)> {
        let mut ids = HashMap::new();
        let mut recordings = HashMap::new();
        for (i, t) in s.tracks.iter().enumerate() {
            ids.insert(&t.id, i);
            recordings.entry(t.key()).or_insert(i);
        }
        self.content
            .items
            .iter()
            .enumerate()
            .filter_map(|(slot, e)| {
                ids.get(&e.id)
                    .or_else(|| recordings.get(e.recording.as_deref()?))
                    .copied()
                    .map(|i| (slot, i))
            })
            .collect()
    }
}
#[derive(Clone)]
pub struct Api {
    pub local: bool,
    pub client: Client,
    pub root: Url,
    pub token: String,
}
#[derive(Serialize, Deserialize)]
pub struct Gain {
    pub db: f64,
    pub peak: f64,
}
#[derive(Deserialize, Default)]
pub struct ArtistCard {
    pub description: Option<String>,
    pub article: Option<String>,
    pub members: Option<Vec<Member>>,
    pub details: Option<Details>,
    revision: Option<i64>,
    hash: Option<String>,
}
#[derive(Deserialize)]
pub struct Member {
    pub name: String,
}
#[derive(Deserialize)]
pub struct Details {
    pub bio: Option<String>,
    top: Option<Vec<Hit>>,
    dates: Option<HashMap<String, String>>,
}
#[derive(Deserialize)]
struct Hit {
    key: String,
    title: String,
    duration: f64,
}

impl ArtistCard {
    pub fn rank(&self, t: &Track) -> usize {
        let Some(top) = self.details.as_ref().and_then(|d| d.top.as_ref()) else {
            return usize::MAX;
        };
        let title = t.title.trim().to_lowercase();
        top.iter()
            .position(|hit| {
                if let Some(key) = t.recording.as_deref().filter(|k| k.starts_with("deezer:")) {
                    hit.key == key
                } else {
                    hit.title.trim().to_lowercase() == title
                        && (hit.duration - t.duration).abs() <= 4.
                }
            })
            .unwrap_or(usize::MAX)
    }
    pub fn date<'a>(&'a self, t: &'a Track) -> &'a str {
        t.date
            .as_deref()
            .filter(|d| !d.is_empty())
            .or_else(|| {
                self.details
                    .as_ref()?
                    .dates
                    .as_ref()?
                    .get(&t.album)
                    .map(String::as_str)
            })
            .unwrap_or("")
    }
    fn photo(&self) -> Option<String> {
        if let Some(hash) = self
            .hash
            .as_deref()
            .filter(|v| v.len() == 64 && v.bytes().all(|c| c.is_ascii_hexdigit()))
        {
            return Some(format!("artist-photos/{hash}/thumb.jxl"));
        }
        Some(format!("artist-profiles/{}/thumb.jxl", self.revision?))
    }
}
#[test]
fn card_uses_only_valid_photos_and_matches() {
    let c: ArtistCard = serde_json::from_value(json!({"revision":1,"hash":"../","details":{"top":[{"key":"deezer:2","title":"Hit","duration":120}]}})).unwrap();
    let mut t: Track = serde_json::from_value(json!({"format":"flac","id":"a","artist":"Group","album":"Album","title":"Hit","duration":123})).unwrap();
    assert_eq!(c.photo().unwrap(), "artist-profiles/1/thumb.jxl");
    assert_eq!(c.rank(&t), 0);
    t.recording = Some("deezer:3".into());
    assert_eq!(c.rank(&t), usize::MAX);
}

impl Api {
    pub fn artist_card(&self, key: &str) -> Option<(ArtistCard, Option<Vec<u8>>)> {
        let mut path = self.root.join("artist-card").ok()?;
        path.query_pairs_mut().append_pair("artist", key);
        let card: ArtistCard = self.get(path.as_str()).ok()?.json().ok()?;
        let photo = card.photo().and_then(|p| self.image(&p));
        Some((card, photo))
    }

    pub fn gain(&self, id: &str) -> Option<Gain> {
        self.get(&format!("tracks/{id}/gain")).ok()?.json().ok()
    }
    pub fn get(&self, path: &str) -> reqwest::Result<reqwest::blocking::Response> {
        self.read(path)?.error_for_status()
    }
    pub fn read(&self, path: &str) -> reqwest::Result<reqwest::blocking::Response> {
        let mut request = self
            .client
            .get(self.root.join(path).unwrap())
            .header(COOKIE, format!("sideb={}", self.token));
        if path.ends_with(".jxl") || path.contains("/cover?size=") {
            request = request.header("Accept", "image/jxl");
        }
        request.send()
    }
    pub fn like(
        &self,
        key: &str,
        value: bool,
        context: Option<sideb_recommendations::Vector>,
    ) -> bool {
        let body = json!([{"id":uuid::Uuid::new_v4().to_string(),"kind":"like","track":key,"value":value,"context":context}]);
        self.post("listener", &body)
            .is_ok_and(|r| r.status().is_success())
    }
    pub fn post(
        &self,
        path: &str,
        body: &serde_json::Value,
    ) -> reqwest::Result<reqwest::blocking::Response> {
        self.json_post(path, body).send()
    }

    pub fn json_post(
        &self,
        path: &str,
        body: &serde_json::Value,
    ) -> reqwest::blocking::RequestBuilder {
        self.client
            .post(self.root.join(path).unwrap())
            .header("x-sideb", "1")
            .header(COOKIE, format!("sideb={}", self.token))
            .json(body)
    }
    pub fn save_list(&self, mut body: serde_json::Value) -> Result<Playlist, &'static str> {
        let error = "Не удалось сохранить плейлист";
        let r = self.post("playlists", &body).map_err(|_| error)?;
        if r.status() == 409 {
            return Err("Плейлист изменён на сервере. Обновите список");
        }
        if !r.status().is_success() {
            return Err(error);
        }
        body["id"] = r.json::<serde_json::Value>().map_err(|_| error)?["id"].clone();
        body["version"] = json!(body["version"].as_i64().unwrap_or(0) + 1);
        serde_json::from_value(body).map_err(|_| error)
    }
    pub fn art(&self, id: &str, size: u32) -> Option<Vec<u8>> {
        self.image(&format!("tracks/{id}/cover?size={size}"))
    }
    fn image(&self, path: &str) -> Option<Vec<u8>> {
        let r = self.get(path).ok()?;
        use std::io::Read;
        let mut data = Vec::new();
        r.take(8 * 1024 * 1024).read_to_end(&mut data).ok()?;
        Some(data)
    }
    pub fn wave(&self, id: &str) -> Vec<u8> {
        self.get(&format!("tracks/{id}/waveform"))
            .and_then(|r| r.json())
            .unwrap_or_default()
    }
}
pub struct Session {
    pub scanning: bool,
    pub core: Option<crate::local::Core>,
    pub cached: std::collections::HashSet<String>,
    pub profile: Profile,
    pub offline: bool,
    pub files: std::collections::HashMap<String, std::path::PathBuf>,
    pub api: Api,
    pub playlists: Vec<Playlist>,
    pub warning: &'static str,
    pub tracks: Vec<Track>,
}

fn server(address: &str) -> Result<Url, &'static str> {
    let mut url = Url::parse(address.trim()).map_err(|_| "Укажите полный адрес сервера")?;
    let local = matches!(url.host_str(), Some("localhost" | "127.0.0.1" | "[::1]"));
    if !(url.scheme() == "https" || (local && url.scheme() == "http"))
        || !url.username().is_empty()
        || url.password().is_some()
        || !url.has_host()
    {
        return Err("Для подключения нужен HTTPS");
    }
    url.set_fragment(None);
    url.set_query(None);
    let base = url.path().trim_end_matches('/').trim_end_matches("/api");
    url.set_path(&format!("{base}/api/"));
    Ok(url)
}

impl Session {
    pub fn login(address: &str, password: &str) -> Result<Self, &'static str> {
        let root = server(address)?;
        let client = Client::builder()
            .redirect(Policy::none())
            .timeout(Duration::from_secs(30))
            .build()
            .map_err(|_| "Не удалось создать клиент")?;
        let response = client
            .post(root.join("login").unwrap())
            .json(password)
            .send()
            .map_err(|_| "Сервер недоступен. Проверьте адрес и сеть")?;
        if !response.status().is_success() {
            return Err("Проверьте адрес сервера и пароль");
        }
        let token = response
            .headers()
            .get_all(SET_COOKIE)
            .iter()
            .filter_map(|v| v.to_str().ok())
            .find_map(|s| s.split(';').next()?.strip_prefix("sideb="))
            .filter(|s| !s.is_empty() && !s.contains('\0'))
            .ok_or("Сервер не вернул сессию")?
            .to_owned();
        Self::fetch(
            Api {
                local: false,
                root,
                token,
                client,
            },
            false,
        )
    }
    pub fn resume(address: &str, token: String) -> Result<Self, &'static str> {
        let root = server(address)?;
        let client = Client::builder()
            .redirect(Policy::none())
            .connect_timeout(Duration::from_secs(4))
            .timeout(Duration::from_secs(30))
            .build()
            .map_err(|_| "Не удалось создать клиент")?;
        Self::fetch(
            Api {
                local: false,
                client,
                root,
                token,
            },
            true,
        )
    }
    pub fn local(address: &str, token: String) -> Result<Self, &'static str> {
        let client = Client::builder()
            .no_proxy()
            .redirect(Policy::none())
            .timeout(Duration::from_secs(30))
            .build()
            .map_err(|_| "Ошибка HTTP")?;
        Self::fetch(
            Api {
                local: true,
                root: server(address)?,
                client,
                token,
            },
            false,
        )
    }
    pub fn fetch(api: Api, restore: bool) -> Result<Self, &'static str> {
        let mut stored = crate::storage::scan(&api);
        let cached = stored
            .iter()
            .filter(|(_, path)| path.with_extension("cache").is_file())
            .map(|(t, _)| t.id.clone())
            .collect();
        let files = stored
            .iter()
            .map(|(t, file)| (t.id.clone(), file.clone()))
            .collect();
        let scanning;
        let mut tracks = match api
            .get(if api.local {
                "desktop/tracks"
            } else {
                "tracks"
            })
            .and_then(|r| r.json::<Catalog>())
        {
            Ok(c) => {
                scanning = c.scan.as_deref() == Some("running");
                c.tracks
            }
            Err(e) if e.status().is_some_and(|s| s == 401 || s == 403) => {
                return Err("Сессия истекла. Войдите снова");
            }
            Err(_) if restore && !stored.is_empty() => {
                return Ok(Self {
                    api,
                    files,
                    cached,
                    tracks: stored.into_iter().map(|(t, _)| t).collect(),
                    profile: Profile::default(),
                    playlists: vec![],
                    scanning: false,
                    core: None,
                    offline: true,
                    warning: "Офлайн · доступны загрузки",
                });
            }
            Err(_) => return Err("Не удалось загрузить медиатеку"),
        };
        let ids: std::collections::HashSet<_> = tracks.iter().map(|t| t.id.clone()).collect();
        tracks.extend(
            stored
                .drain(..)
                .filter(|(t, _)| !ids.contains(&t.id))
                .map(|(t, _)| t),
        );
        crate::storage::flush_events(&api);
        let listener = api.get("listener").and_then(|r| r.json::<Listener>());
        let lists = api.get("playlists").and_then(|r| r.json());
        let warning = if listener.is_err() || lists.is_err() {
            "Часть медиатеки недоступна"
        } else {
            ""
        };
        let profile = listener.map(|l| l.profile).unwrap_or_default();
        Ok(Self {
            files,
            cached,
            scanning,
            core: None,
            offline: false,
            profile,
            api,
            tracks,
            playlists: lists.unwrap_or_default(),
            warning,
        })
    }
    pub fn liked(&self, t: &Track) -> bool {
        self.profile.taste.get(t.key()).is_some_and(|v| v.liked)
    }
    pub fn stream(&self, i: usize) -> Url {
        let mut url = self.api.root.clone();
        url.path_segments_mut()
            .unwrap()
            .pop_if_empty()
            .extend(["tracks", &self.tracks[i].id]);
        if let Some(version) = &self.tracks[i].mesh_version {
            let mut mesh = self.api.root.clone();
            mesh.path_segments_mut().unwrap().pop_if_empty().extend([
                "siftmesh",
                "audio",
                &self.tracks[i].id,
                version,
            ]);
            return mesh;
        }
        if self.api.local
            && matches!(
                self.tracks[i].format.as_str(),
                "flac" | "wav" | "mp3" | "m4a" | "opus"
            )
            && let Some(path) = &self.tracks[i].local_file
            && path.canonicalize().is_ok_and(|p| p == *path)
            && let Ok(file) = Url::from_file_path(path)
        {
            return file;
        }
        if let Some(file) = self.files.get(&self.tracks[i].id) {
            return Url::from_file_path(file).expect("absolute download path");
        }
        url
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn addresses() {
        assert_eq!(
            server(" https://test.example/music/api/ ")
                .unwrap()
                .as_str(),
            "https://test.example/music/api/"
        );
        assert!(server("http://test.example").is_err());
        assert!(server("http://127.0.0.1:8080").is_ok());
        assert!(server("https://user:pass@test.example").is_err());
    }
}
