//! Public BEP 52 distribution. SiftMesh can replicate the approved metainfo.
//! Audio and artwork remain on BitTorrent.
use crate::{App, catalog, mesh, operations};
use anyhow::{Context, Result, ensure};
use axum::{
    Json,
    extract::{Path as Param, Request, State},
    http::StatusCode,
    response::{IntoResponse, Response},
};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{
    collections::{HashMap, HashSet},
    path::{Path, PathBuf},
    time::{Duration, Instant},
};
use std::{net::SocketAddr, sync::LazyLock};

use tokio::{
    fs,
    io::AsyncWriteExt,
    sync::{Mutex, Notify},
    time::timeout,
};
use ztorrent_rust::{AddOptions, Client, Version};

pub(crate) mod artwork;
pub(crate) mod availability;
pub(crate) mod community;
mod discovery;
mod packaging;
mod picture;
mod playback;
pub mod portraits;
pub mod profiles;
mod publication;
mod reader;
mod recovery;
pub(crate) mod resume;
pub mod saved;
#[cfg(test)]
mod tests;
mod transfer;
mod variants;
pub mod webseed;

#[cfg(test)]
use packaging::publish;
use packaging::publish_at;
#[cfg(all(test, unix))]
pub(crate) use publication::check_import_pin;
pub(crate) use publication::{configure, publish_all, share, shares};
pub(crate) use recovery::start;
use transfer::{complete, fetch};
use variants::{Offer, Variant};

const TRACK: usize = 160 << 20;
const FORMATS: [&str; 4] = ["flac", "mp3", "m4a", "opus"];
const MAGNET: &str = "magnet:?xt=urn:btmh:1220";

fn document(source: &str, id: &str) -> String {
    format!(
        "{source}-{}",
        &format!("{:x}", Sha256::digest(id.as_bytes()))[..32]
    )
}
fn valid(id: &str, prefix: &str) -> bool {
    id.strip_prefix(prefix)
        .and_then(|v| v.strip_prefix('-'))
        .is_some_and(|s| s.len() == 32 && s.bytes().all(|b| b.is_ascii_hexdigit()))
}
#[derive(Clone)]
struct Config {
    source: String,
    peer: &'static str,
    socket: PathBuf,
}
impl Config {
    fn load() -> Option<Self> {
        let source = std::env::var("SIDEB_ALBUM_SOURCE").ok()?;
        if source == "desktop" {
            return Some(Self {
                source,
                peer: "mesh",
                socket: PathBuf::new(),
            });
        }
        let peer = match source.as_str() {
            "mac" => "nas",
            "nas" => "mac",
            _ => return None,
        };
        let socket = PathBuf::from(std::env::var_os("SIDEB_MESH_SOCKET")?);
        Some(Self {
            source,
            peer,
            socket,
        })
    }
}

pub async fn wave(State(s): State<App>, Param(id): Param<String>) -> Response {
    if mesh::community_audio::enabled() {
        return mesh::community_audio::query(&s, &id, false, true)
            .await
            .unwrap_or_else(|_| StatusCode::SERVICE_UNAVAILABLE.into_response());
    }
    let Some(c) = Config::load() else {
        return StatusCode::NO_CONTENT.into_response();
    };
    let mut picks = WavePicks::default();
    let work = async {
        let local: HashMap<_, _> =
            sqlx::query_scalar::<_, String>("SELECT id FROM files WHERE available=1")
                .fetch_all(&s.db)
                .await?
                .into_iter()
                .map(|k| (document(&c.source, &k), k))
                .collect();
        let seed = if valid(&id, c.peer) {
            id
        } else {
            let key = document(&c.source, &id);
            ensure!(local.contains_key(&key), "unknown seed");
            key
        };
        // A small remote catalog can disappear from the global top 40. Rank
        // published recordings separately, without displacing closer local hits.
        for published_only in [false, true] {
            let reply = search(&c, &seed, published_only).await?;
            if reply["grouped"] != true || reply["partial"] != false {
                return Ok(Some(StatusCode::ACCEPTED.into_response()));
            }
            picks.collect(&c, &seed, &local, &reply, published_only)?;
            if picks.remote.len() >= REMOTE_TARGET {
                break;
            }
        }
        picks.finish();
        Ok::<_, anyhow::Error>(None)
    };
    match timeout(Duration::from_secs(4), work).await {
        Ok(Ok(Some(response))) => response,
        Ok(Ok(None)) => {
            availability::prefer(&mut picks.remote, &mut picks.order).await;
            OFFERS.lock().await.extend(picks.offers);
            Json(json!({"order":picks.order,"remote":picks.remote})).into_response()
        }
        Ok(Err(_)) => StatusCode::SERVICE_UNAVAILABLE.into_response(),
        Err(_) => StatusCode::GATEWAY_TIMEOUT.into_response(),
    }
}

const REMOTE_TARGET: usize = 6;
const PER_ALBUM: usize = 2;

async fn search(c: &Config, seed: &str, published: bool) -> Result<Value> {
    let mut filters = vec![json!({"op":"contains","field":"available_to","value":c.source})];
    if published {
        // Both catalog versions mark published tracks as visible to both nodes.
        filters.push(json!({"op":"contains","field":"available_to","value":c.peer}));
    }
    let limit = if published { 500 } else { 40 };
    mesh::local_node(
        &c.socket,
        &json!({"op":"search","query":{"limit":limit,"filters":filters,
            "similar":{"space":"clap-music-3windows-v1","target":{"id":seed}}}}),
    )
    .await
}

#[derive(Default)]
struct WavePicks {
    order: Vec<String>,
    remote: Vec<Value>,
    albums: HashMap<String, usize>,
    deferred: Vec<Value>,
    offers: HashMap<String, Offer>,
}

impl WavePicks {
    // When the peer has too few releases, fill remaining slots in CLAP order.
    fn finish(&mut self) {
        for track in self.deferred.drain(..) {
            let id = track["id"].as_str().unwrap();
            if self.remote.len() < REMOTE_TARGET {
                self.order.push(id.to_owned());
                self.remote.push(track);
            } else {
                self.offers.remove(id);
            }
        }
    }

    fn collect(
        &mut self,
        c: &Config,
        seed: &str,
        local: &HashMap<String, String>,
        reply: &Value,
        published: bool,
    ) -> Result<()> {
        for hit in reply["hits"].as_array().context("missing hits")? {
            if published && self.remote.len() >= REMOTE_TARGET {
                break;
            }
            let ids = hit["recording_ids"].as_array().context("missing group")?;
            if ids.iter().any(|i| i == seed) {
                continue;
            }
            if let Some(k) = ids.iter().find_map(|i| local.get(i.as_str()?)) {
                if !published {
                    self.order.push(k.clone());
                }
                continue;
            }
            let key = hit["id"].as_str().context("missing id")?;
            if self.remote.len() >= REMOTE_TARGET
                || !valid(key, c.peer)
                || ids.iter().any(|i| !valid(i.as_str().unwrap_or(""), c.peer))
                || self.offers.contains_key(key)
            {
                continue;
            }
            let f = &hit["fields"];
            let Some(offer) = Offer::parse(hit) else {
                continue;
            };
            let version = offer.version();
            let hash = offer.variants[0].hash.clone();
            let variants = serde_json::to_value(&offer.variants)?;
            self.offers.insert(key.to_owned(), offer);
            let track = json!({"id":key,"meshVersion":version,"variants":variants,
                "format":"Torrent v2","duration":0,
                "title":f["title"].as_str().unwrap_or("Без названия"),
                "artist":f["artist"].as_str().unwrap_or_default(),"album":f["album"].as_str().unwrap_or_default(),
                "genre":f["genres"].as_array().map(|v|v.iter().filter_map(Value::as_str).collect::<Vec<_>>().join("; ")),
                "origin":if c.peer=="nas" {"Synology"} else {"Mac"}});
            let count = self.albums.entry(hash.to_owned()).or_default();
            if *count >= PER_ALBUM {
                self.deferred.push(track);
            } else {
                *count += 1;
                self.order.push(key.to_owned());
                self.remote.push(track);
            }
        }
        Ok(())
    }
}

fn valid_hash(h: &str) -> bool {
    h.len() == 64 && h.bytes().all(|c| c.is_ascii_hexdigit())
}

async fn client(dir: &Path, public: bool, ram: bool, port: u16) -> Result<Client> {
    let bind = if public {
        ([0, 0, 0, 0], port)
    } else {
        ([127, 0, 0, 1], 0)
    };
    let mut b = discovery::configure(
        crate::jobs::Utp::apply(Client::builder())
            .download_dir(dir)
            .listen(bind.into()),
        public,
    )
    .read_only_seeds()
    .peer_exchange(public);
    if public && let Some(range) = std::env::var_os("SIDEB_RTC_PORT_RANGE") {
        let range = range.to_str().context("invalid SIDEB_RTC_PORT_RANGE")?;
        let (first, last) = range
            .split_once('-')
            .context("invalid SIDEB_RTC_PORT_RANGE")?;
        b = b.rtc_port_range(first.parse()?, last.parse()?);
    }
    if ram {
        b = b.ram_bytes(TRACK + (16 << 20));
    }
    b.build().await
}

// The ordered member list includes each file stamp. Keep approved layouts
// across restarts without making a second copy of any encoded track.
fn pin_key(raw: &str) -> String {
    format!("{:x}", Sha256::digest(raw.as_bytes()))
}

struct SeedDir {
    path: PathBuf,
    keep: bool,
}
impl Drop for SeedDir {
    fn drop(&mut self) {
        if !self.keep {
            let _ = std::fs::remove_dir_all(&self.path);
        }
    }
}
struct Album {
    torrent: ztorrent_rust::Torrent,
    encoded: Vec<crate::quality::SeedFile>,
    dir: SeedDir,
    artwork: bool,
    variants: Vec<Vec<Variant>>,
}

impl Album {
    async fn release(mut self) -> Result<()> {
        for file in self.encoded.drain(..) {
            file.release().await?;
        }
        self.dir.keep = false;
        Ok(())
    }

    fn hash(&self) -> Result<String> {
        torrent_hash(&self.torrent)
    }
}
fn torrent_hash(torrent: &ztorrent_rust::Torrent) -> Result<String> {
    let uri = torrent.magnet()?;
    Ok(uri
        .split('&')
        .next()
        .unwrap_or_default()
        .strip_prefix(MAGNET)
        .filter(|h| valid_hash(h))
        .context("missing v2 infohash")?
        .to_owned())
}
type Member = (String, String);
#[derive(Default)]
struct Seeds {
    client: tokio::sync::OnceCell<Client>,
    active: Mutex<HashMap<String, Album>>,
    portraits: HashMap<String, ztorrent_rust::Torrent>,
}
// Restores and the single publisher work on disjoint albums. Manual changes require exclusive access.
static SEEDS: LazyLock<tokio::sync::RwLock<Seeds>> = LazyLock::new(Default::default);
static OFFERS: LazyLock<Mutex<HashMap<String, Offer>>> = LazyLock::new(Default::default);
type Row = (String, String, String, String);
async fn rows(db: &sqlx::SqlitePool, source: &str, id: &str) -> Result<Vec<Row>> {
    ensure!(valid(id, source), "bad document");
    let keys = sqlx::query_scalar::<_, String>("SELECT id FROM catalog_files")
        .fetch_all(db)
        .await?;
    let key = keys
        .into_iter()
        .find(|k| document(source, k) == id)
        .context("unknown track")?;
    album_rows(db, &key, true).await
}

async fn album_rows(db: &sqlx::SqlitePool, key: &str, visible: bool) -> Result<Vec<Row>> {
    // Prefer a matched release, otherwise the original album + album artist.
    // Untagged tracks are always singles.
    let view = if visible {
        "library_editions"
    } else {
        "album_editions"
    };
    let rows=sqlx::query_as::<_,Row>(&format!(r#"
       SELECT id,path,stamp,metadata FROM {view} WHERE edition=(SELECT edition FROM {view} WHERE id=?)
       ORDER BY CAST(metadata->>'disc' AS INTEGER),CAST(metadata->>'track' AS INTEGER),metadata->>'title',id LIMIT 257"#))
        .bind(key).fetch_all(db).await?;
    ensure!(
        !rows.is_empty() && rows.len() <= 256,
        "unsupported album size"
    );

    Ok(rows)
}

#[derive(Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize, Clone, Copy)]
struct Profiles {
    #[serde(default)]
    small_pieces: bool,
    #[serde(default)]
    artwork: bool,
    #[serde(default)]
    unified: bool,
    #[serde(default)]
    dual: bool,
    compact: Option<u16>,
    standard: bool,
    original: bool,
}
impl Profiles {
    async fn seed(self, owner: &Client, folder: PathBuf) -> Result<ztorrent_rust::Torrent> {
        let length = if self.small_pieces {
            32 << 10
        } else {
            256 << 10
        };
        owner
            .seed_with_piece_length(folder, Version::V2, discovery::trackers(), length)
            .await
    }

    // Legacy profiles are only used to restore their exact approved infohash.
    fn for_publication(self) -> Self {
        Self {
            unified: true,
            dual: true,
            standard: true,
            compact: None,
            ..self
        }
    }

    fn for_next_album(self, current: Self, manual: bool) -> Self {
        Self {
            artwork: current.artwork && (!manual || self.artwork),
            original: current.original && (!manual || self.original),
            ..current
        }
    }

    fn key(self, raw: &str) -> String {
        if self.dual {
            pin_key(&format!("opus-v2:{raw}"))
        } else if self.unified {
            pin_key(&format!("opus-v1:{raw}"))
        } else {
            pin_key(raw)
        }
    }
}

impl Seeds {
    async fn close_if_idle(&mut self) {
        if self.active.get_mut().is_empty()
            && self.portraits.is_empty()
            && let Some(client) = self.client.take()
        {
            client.close().await;
        }
    }

    async fn owner(&self, root: &Path) -> Result<&Client> {
        self.client
            .get_or_try_init(|| async {
                let port =
                    std::env::var("SIDEB_BT_PORT").map_or(Ok(0), |port| port.parse::<u16>())?;
                client(root, true, false, port).await
            })
            .await
    }

    async fn activate(
        &self,
        s: &App,
        files: &[Row],
        options: Profiles,
        prior: Option<&str>,
    ) -> Result<Album> {
        let root = s.work.canonicalize()?;
        let owner = self.owner(&root).await?;
        publish_at(
            (&root, &s.data.join("cache")),
            files,
            owner,
            options,
            prior,
            Some(&s.db),
            None,
        )
        .await
    }
}
fn members(rows: &[Row]) -> Vec<Member> {
    rows.iter().map(|r| (r.0.clone(), r.2.clone())).collect()
}

pub(crate) async fn publication_roots(s: &App) -> Result<Vec<PathBuf>> {
    let mut roots = s.music.clone();
    let done = sqlx::query_scalar::<_, String>("SELECT id FROM jobs WHERE status='done'")
        .fetch_all(&s.db)
        .await?;
    roots.extend(
        done.into_iter()
            .filter(|id| matches!(id.len(), 40 | 64) && id.bytes().all(|b| b.is_ascii_hexdigit()))
            .map(|id| s.downloads.join(id)),
    );
    Ok(roots)
}

#[derive(Default)]
struct RestoreCatalog {
    version: Option<i64>,
    by_first: HashMap<String, Vec<Row>>,
}

impl RestoreCatalog {
    async fn album(&mut self, db: &sqlx::SqlitePool, first: &str) -> Result<Vec<Row>> {
        // Marking each seed ready changes catalog_state, but not recording_state.
        let version: i64 = sqlx::query_scalar("SELECT version FROM recording_state WHERE id=1")
            .fetch_one(db)
            .await?;
        if self.version != Some(version) {
            self.by_first = all_groups(db, false)
                .await?
                .into_iter()
                .filter(|group| group.len() <= 256)
                .map(|group| (group[0].0.clone(), group))
                .collect();
            self.version = Some(version);
        }
        self.by_first
            .get(first)
            .cloned()
            .context("album has changed")
    }
}

async fn approved(
    s: &App,
    c: &Config,
    files: &[Member],
    catalog: Option<&Mutex<RestoreCatalog>>,
) -> Result<Vec<Row>> {
    let id = &files.first().context("missing tracks")?.0;
    // Keep old physical approvals valid. New approvals can cover a visible copy.
    let physical = match catalog {
        Some(catalog) => catalog.lock().await.album(&s.db, id).await,
        None => album_rows(&s.db, id, false).await,
    };
    let group = match physical {
        Ok(group) if members(&group) == files => group,
        _ => album_rows(&s.db, id, true).await?,
    };
    ensure!(members(&group) == files, "album has changed");
    if c.source != "mac" {
        let roots = publication_roots(s).await?;
        ensure!(
            group
                .iter()
                .all(|r| roots.iter().any(|root| Path::new(&r.1).starts_with(root))),
            "outside published music"
        );
    }
    Ok(group)
}

fn default_profiles() -> Profiles {
    Profiles {
        small_pieces: true,
        artwork: true,
        unified: true,
        dual: true,
        standard: true,
        ..Default::default()
    }
}
async fn profile_settings(db: &sqlx::SqlitePool) -> Result<(bool, Profiles)> {
    let (auto, raw) =
        sqlx::query_as::<_, (bool, String)>("SELECT auto,profiles FROM album_settings WHERE id=1")
            .fetch_one(db)
            .await?;
    let profiles: Profiles = serde_json::from_str(&raw).unwrap_or_else(|_| default_profiles());
    Ok((auto, profiles.for_publication()))
}

async fn all_groups(db: &sqlx::SqlitePool, visible: bool) -> Result<Vec<Vec<Row>>> {
    let view = if visible {
        "library_editions"
    } else {
        "album_editions"
    };
    let raw = sqlx::query_as::<_, (String, String, String, String, String)>(
        &format!(r#"SELECT id,path,stamp,metadata,edition FROM {view}
       ORDER BY edition,CAST(metadata->>'disc' AS INTEGER),CAST(metadata->>'track' AS INTEGER),metadata->>'title',id"#),
    )
    .fetch_all(db)
    .await?;
    let mut groups: Vec<Vec<Row>> = Vec::new();
    let mut last = String::new();
    for (id, path, stamp, metadata, edition) in raw {
        if groups.is_empty() || edition != last {
            groups.push(Vec::new());
            last = edition;
        }
        groups.last_mut().unwrap().push((id, path, stamp, metadata));
    }
    Ok(groups)
}

async fn store_metainfo(db: &mut sqlx::SqliteConnection, hash: &str, album: &Album) -> Result<()> {
    sqlx::query("INSERT INTO album_metainfo(hash,metainfo) VALUES(?,?)
        ON CONFLICT(hash) DO UPDATE SET metainfo=excluded.metainfo WHERE metainfo<>excluded.metainfo AND substr(metainfo,1,8)<>?")
        .bind(hash)
        .bind(album.torrent.metainfo()?)
        .bind(b"d5:SideB".as_slice())
        .execute(&mut *db)
        .await?;
    let (resumed, checked) = resume::save(db, hash, &album.torrent).await?;
    if resumed + checked > 0 {
        eprintln!("seed resume {hash}: resumed={resumed} checked={checked}");
    }
    Ok(())
}

async fn store_seed(
    db: &sqlx::SqlitePool,
    list: &[Member],
    album: &Album,
    mut profiles: Profiles,
    prior: Option<&str>,
) -> Result<()> {
    let hash = album.hash()?;
    profiles.small_pieces = album.torrent.info()?.piece_size == 32 << 10;
    let mut tx = db.begin().await?;
    if let Some(old) = prior {
        let deleted = sqlx::query("DELETE FROM album_seeds WHERE hash=? AND members=?")
            .bind(old)
            .bind(serde_json::to_string(list)?)
            .execute(&mut *tx)
            .await?;
        ensure!(deleted.rows_affected() == 1, "approval changed");
    }
    sqlx::query("INSERT INTO album_seeds(hash,members,ready) VALUES(?,?,1)")
        .bind(&hash)
        .bind(serde_json::to_string(&list)?)
        .execute(&mut *tx)
        .await?;
    store_metainfo(&mut tx, &hash, album).await?;
    sqlx::query("INSERT OR REPLACE INTO album_profiles VALUES(?,?)")
        .bind(&hash)
        .bind(serde_json::to_string(&profiles)?)
        .execute(&mut *tx)
        .await?;
    for ((id, stamp), variants) in list.iter().zip(&album.variants) {
        sqlx::query("INSERT INTO album_variants VALUES(?,?,?,?)")
            .bind(&hash)
            .bind(id)
            .bind(stamp)
            .bind(serde_json::to_string(variants)?)
            .execute(&mut *tx)
            .await?;
    }
    tx.commit().await?;
    Ok(())
}

pub async fn uploads() -> Json<Value> {
    let manager = SEEDS.read().await;
    let active = manager.active.lock().await;
    let (mut up, mut bytes, mut peers, mut incoming, mut requests) =
        (0u64, 0u64, 0usize, 0usize, 0usize);
    for torrent in active
        .values()
        .map(|a| &a.torrent)
        .chain(manager.portraits.values())
    {
        if let Ok(st) = torrent.status() {
            up += st.upload_bps;
            bytes += st.uploaded_bytes;
            peers += st.peers;
        }
        if let Ok(activity) = torrent.activity() {
            incoming += activity.connections.iter().filter(|c| c.incoming).count();
            requests += activity.requests;
        }
    }
    Json(
        json!({"albums":active.len(),"artists":manager.portraits.len(),"up":up,"bytes":bytes,"peers":peers,"incoming":incoming,"requests":requests}),
    )
}

async fn offered(id: &str, version: &str) -> Option<Offer> {
    if valid(id, "mesh") {
        return community::offered(id, version).await;
    }
    let c = Config::load()?;
    if !valid(id, c.peer) {
        return None;
    }
    OFFERS
        .lock()
        .await
        .get(id)
        .filter(|o| o.version() == version)
        .cloned()
}
// Only reattach a saved file when both its pinned representation and file
// stamp match. A transcoded library copy cannot satisfy a byte range of its source.
async fn restore_cached(s: &App, id: &str, offer: &Offer) {
    let Ok(Some((path, stamp, version))) = sqlx::query_as::<_, (String, String, String)>(
        "SELECT path,stamp,tags->>'meshVariant' FROM saved_recordings JOIN files ON file_id=id WHERE remote=? AND available=1 AND tags->>'meshVariant' IS NOT NULL"
    ).bind(id).fetch_optional(&s.db).await else { return };
    let Some(v) = offer.variants.iter().find(|v| v.version() == version) else {
        return;
    };
    let root = s.data.join("albums");
    if v.cached(&root, id) {
        return;
    }
    let Ok(meta) = fs::symlink_metadata(&path).await else {
        return;
    };
    let Some(ext) = Path::new(&path).extension().and_then(|e| e.to_str()) else {
        return;
    };
    if meta.is_file()
        && FORMATS.contains(&ext)
        && (v.legacy() || ext == v.format)
        && v.valid_size(meta.len() as usize)
        && catalog::file_stamp(&meta).ok() == Some(stamp)
    {
        let _ = fs::hard_link(&path, root.join(format!("{}.{}", v.key(id), ext))).await;
    }
}

async fn first_bytes<'a>(root: &Path, id: &str, v: &'a Variant) -> Option<&'a Variant> {
    let mut handle = fetch(root, v, &v.key(id)).await.ok()?;
    transfer::started(&mut handle).await.then_some(v)
}

async fn choose<'a>(
    root: &Path,
    id: &str,
    ranked: &'a [Variant],
    fast: bool,
) -> Option<&'a Variant> {
    for pair in ranked.chunks(2) {
        let first = first_bytes(root, id, &pair[0]);
        let Some(other) = pair.get(1) else {
            return first.await;
        };
        tokio::pin!(first);
        // Give the preferred profile a head start. A slow peer can still win
        // after the alternate begins. Pin the winner before serving any bytes.
        let delay = if fast { 3 } else { 12 };
        tokio::select! {
            result = &mut first => {
                if result.is_some() { return result; }
                if let Some(v) = first_bytes(root, id, other).await { return Some(v); }
            }
            _ = tokio::time::sleep(Duration::from_secs(delay)) => {
                let second = first_bytes(root, id, other);
                tokio::pin!(second);
                let winner = tokio::select! {
                    a = &mut first => if a.is_some() { a } else { second.await },
                    b = &mut second => if b.is_some() { b } else { first.await },
                };
                if winner.is_some() { return winner; }
            }
        }
    }
    None
}

async fn serve_variant(
    s: &App,
    id: &str,
    v: &Variant,
    kind: &str,
    req: Request,
) -> Result<Response> {
    let root = s.data.join("albums");

    let handle = fetch(&root, v, &v.key(id)).await?;
    if kind.starts_with("apple-") && transfer::is_ogg(handle.clone()).await? {
        // Older seeds contain Ogg with variable packet sizes. Build a
        // seekable MP4 sample table once, preserving the Opus packets.
        let path = complete(handle).await?;
        return crate::quality::apple_opus(s, id, &v.version(), &path, None, 0., req).await;
    }
    if kind == "mp3" {
        let path = complete(handle).await?;
        return catalog::serve_audio(s, id, &v.version(), "mp3", &path, req)
            .await
            .map_err(|e| e.0);
    }
    transfer::response(handle, req).await
}

pub async fn media(
    State(s): State<App>,
    Param((id, version, kind)): Param<(String, String, String)>,
    req: Request,
) -> Response {
    let Some(offer) = offered(&id, &version).await else {
        return StatusCode::NOT_FOUND.into_response();
    };
    let apple = kind.strip_prefix("apple-");
    let profile = apple.unwrap_or(&kind);
    let rate = match profile {
        "original" => 0,
        "audio" | "mp3" => 160,
        _ => match crate::quality::rate(profile) {
            Some(k) => k,
            None => return StatusCode::BAD_REQUEST.into_response(),
        },
    };
    let root = s.data.join("albums");
    restore_cached(&s, &id, &offer).await;
    let query = req.uri().query().unwrap_or_default();
    if let Some(pin) = query.strip_prefix("variant=") {
        let Some(v) = offer.variants.iter().find(|v| v.version() == pin) else {
            return StatusCode::NOT_FOUND.into_response();
        };
        return match serve_variant(&s, &id, v, &kind, req).await {
            Ok(response) => response,
            Err(e) => {
                eprintln!("album download: {e:#}");
                StatusCode::BAD_GATEWAY.into_response()
            }
        };
    }
    // A redirect pins the representation across byte ranges, including after
    // throughput estimates change. Never splice bytes from distinct encodes.
    let mut ranked = offer.ranked(&root, &id, rate, query != "fast=0");
    if apple.is_some() && rate > 0 {
        // A downgrade requested by the buffer monitor must not keep selecting
        // an already cached, larger representation merely because it is local.
        ranked.sort_by_key(|v| !(v.format == "opus" && v.rate == u32::from(rate)));
    }
    let mut seen = std::collections::HashSet::new();
    ranked.retain(|v| seen.insert(v.version()));
    match timeout(
        Duration::from_secs(60),
        choose(&root, &id, &ranked, query != "fast=0"),
    )
    .await
    {
        Ok(Some(v)) => {
            let url = format!(
                "/api/siftmesh/audio/{id}/{version}/{kind}?variant={}",
                v.version()
            );
            axum::response::Redirect::temporary(&url).into_response()
        }
        Ok(None) => StatusCode::BAD_GATEWAY.into_response(),
        Err(_) => StatusCode::GATEWAY_TIMEOUT.into_response(),
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn cue_image_profiles() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let root = dir.path().canonicalize()?;
    let library = root.join("completed");
    let work = root.join("work");
    for folder in [&library, &work, &root.join("cache")] {
        fs::create_dir(folder).await?;
    }
    let image = library.join("Album.flac");
    let status = std::process::Command::new("ffmpeg")
        .args([
            "-nostdin",
            "-v",
            "error",
            "-f",
            "lavfi",
            "-i",
            "aevalsrc=if(lt(t\\,1.4)\\,0\\,0.5*sin(2*PI*440*t)):s=44100:d=4",
        ])
        .arg(&image)
        .status()?;
    assert!(status.success());
    let original = fs::read(&image).await?;
    let db = sqlx::SqlitePool::connect("sqlite::memory:").await?;
    catalog::init(&db).await?;
    assert_eq!(catalog::scan(&db, &library).await?, 1);
    let cue = library.join("disc.CUE");
    let text = r#"PERFORMER "Группа"
TITLE "Альбом"
REM DISCNUMBER 2
FILE "album.wav" WAVE
 TRACK 01 AUDIO
 TITLE "Тишина"
 INDEX 01 00:00:00
 TRACK 02 AUDIO
 TITLE "Тон"
 INDEX 00 00:01:00
 INDEX 01 00:01:30"#;
    fs::write(&cue, encoding_rs::WINDOWS_1251.encode(text).0).await?;
    let duplicate = library.join("disc (UTF-8).cue");
    fs::write(
        &duplicate,
        format!("\u{feff}{}", text.replace('\n', "\r\n")),
    )
    .await?;
    sqlx::query("INSERT INTO jobs(id,source,status) VALUES('completed','test','done')")
        .execute(&db)
        .await?;
    assert_eq!(catalog::refresh_imports(&db, &root).await?, 2);
    assert_eq!(catalog::refresh_imports(&db, &root).await?, 0);
    assert_eq!(catalog::scan(&db, &library).await?, 2);
    let rows = sqlx::query_as::<_, Row>(
        "SELECT id,path,stamp,metadata FROM catalog_files ORDER BY tags->>'track'",
    )
    .fetch_all(&db)
    .await?;
    assert_eq!(rows.len(), 2);
    let tags: Value = serde_json::from_str(&rows[1].3)?;
    assert_eq!(tags["title"], "Тон");
    assert_eq!(tags["albumArtist"], "Группа");
    assert_eq!(tags["disc"], "2");
    assert_eq!(tags["duration"], 2.6);
    let owner = client(&work, false, false, 0).await?;
    let seed = publish(
        &work,
        &rows,
        &owner,
        Profiles {
            unified: true,
            dual: true,
            original: true,
            ..Default::default()
        },
        None,
    )
    .await?;
    for i in 0..6 {
        let ext = if i % 3 == 2 { "flac" } else { "opus" };
        let path = seed.dir.path.join(format!("album/{i:04}.{ext}"));
        let out = std::process::Command::new("ffmpeg")
            .args(["-v", "error", "-i"])
            .arg(path)
            .args(["-ar", "48000", "-ac", "1", "-f", "s16le", "-"])
            .output()?;
        assert!(out.status.success());
        assert_eq!(
            out.stdout.len(),
            if i < 3 { 134400 } else { 249600 },
            "track {i}"
        );
        assert_eq!(out.stdout.iter().all(|&b| b == 0), i < 3);
    }
    assert_eq!(fs::read(image).await?, original);
    fs::write(&cue, text.replace("01:30", "01:45")).await?;
    assert_eq!(catalog::scan(&db, &library).await?, 0);
    fs::remove_file(duplicate).await?;
    assert_eq!(catalog::scan(&db, &library).await?, 2);
    let changed = sqlx::query_as::<_, (String, String)>(
        "SELECT id,stamp FROM catalog_files WHERE tags->>'track'='2'",
    )
    .fetch_one(&db)
    .await?;
    assert_eq!(changed.0, rows[1].0);
    assert_ne!(changed.1, rows[1].2);
    Ok(())
}
