//! Separate opt-ins for public reading and sharing. No private mesh configuration,
//! track identifiers or paths are passed to the guest process.
use super::*;

const BASE: &str = "SELECT mode,receive,revision,report FROM mesh_sharing WHERE id=1";
type Settings = (String, bool, i64, String);

pub(crate) async fn settings(s: &Server) -> anyhow::Result<Settings> {
    Ok(sqlx::query_as(BASE).fetch_one(&s.db).await?)
}
pub(super) async fn policies(s: &Server) -> anyhow::Result<BTreeMap<String, String>> {
    Ok(sqlx::query_as("SELECT author,policy FROM mesh_trust")
        .fetch_all(&s.db)
        .await?
        .into_iter()
        .collect())
}
#[derive(Deserialize, Default)]
pub struct View {
    #[serde(default)]
    map: bool,
}

async fn neighbors(path: &Path, local: bool) -> anyhow::Result<Vec<Value>> {
    use sqlx::{Connection, sqlite::SqliteConnectOptions};
    let mut db = sqlx::SqliteConnection::connect_with(
        &SqliteConnectOptions::new()
            .filename(path)
            .read_only(true)
            .busy_timeout(Duration::from_millis(300)),
    )
    .await?;
    // Core v2 counts authenticated contacts over the last two minutes.
    let rows = sqlx::query_as::<_, (String, i64, Option<String>)>(
        "SELECT peer,seen,relay FROM routes LEFT JOIN via USING(peer)
         WHERE scope=? AND seen > unixepoch('subsec')*1000-120000
         AND seen <= unixepoch('subsec')*1000 ORDER BY seen DESC,peer LIMIT 32",
    )
    .bind(format!("neighbors/{local}"))
    .fetch_all(&mut db)
    .await?;
    Ok(rows
        .into_iter()
        .map(|(peer, seen, relay)| json!({"peer":peer,"seen":seen,"relay":relay}))
        .collect())
}

pub async fn status(State(s): State<App>, Query(view): Query<View>) -> Result<Json<Value>> {
    let (mode, receive, revision, raw) = settings(&s).await?;
    let report: Value = serde_json::from_str(&raw)?;
    if view.map {
        let local = initial_peers().iter().all(|addr| {
            addr.split('/')
                .nth(2)
                .and_then(|ip| ip.parse::<std::net::IpAddr>().ok())
                .is_some_and(|ip| ip.is_loopback())
        });
        let path = s.data.join("siftmesh-community/neighbors.db");
        let contacts = neighbors(&path, local).await.ok();
        return Ok(Json(json!({"report":report,"neighbors":contacts})));
    }
    let albums=sqlx::query_as::<_,(String,i64,i64)>("SELECT album_key,count(*),count(m.file_id) FROM album_files f LEFT JOIN mesh_selected m ON m.file_id=f.id AND m.stamp=f.stamp GROUP BY album_key ORDER BY album_key").fetch_all(&s.db).await?;
    Ok(Json(
        json!({"mode":mode,"receive":receive,"revision":revision,"report":report,"albums":albums,"policies":policies(&s).await?}),
    ))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Change {
    revision: i64,
    receive: Option<bool>,
    mode: Option<String>,
    #[serde(default)]
    consent: bool,
    #[serde(default)]
    albums: Vec<String>,
}

pub async fn configure(State(s): State<App>, Json(input): Json<Change>) -> Result<Response> {
    let _guard = s.mesh.sharing.lock().await;
    let mut tx = s.db.begin().await?;
    if input.receive.is_none() && input.mode.is_none() {
        return Ok(StatusCode::BAD_REQUEST.into_response());
    }
    if let Some(mode) = &input.mode {
        if !matches!(mode.as_str(), "off" | "all" | "selected")
            || (mode != "off" && !input.consent)
            || (mode == "selected" && input.albums.is_empty())
        {
            return Ok((
                StatusCode::BAD_REQUEST,
                "Подтвердите публикацию и выберите альбомы.",
            )
                .into_response());
        }
        sqlx::query("DELETE FROM mesh_selected")
            .execute(&mut *tx)
            .await?;
        if mode == "selected" {
            let added=sqlx::query("INSERT INTO mesh_selected SELECT id,stamp FROM album_files WHERE album_key IN (SELECT value FROM json_each(?))")
                .bind(serde_json::to_string(&input.albums)?).execute(&mut *tx).await?;
            if added.rows_affected() == 0 {
                return Ok((StatusCode::CONFLICT, "Альбомы изменились").into_response());
            }
        }
    }
    let result=sqlx::query("UPDATE mesh_sharing SET receive=coalesce(?,receive),mode=coalesce(?,mode),revision=revision+1 WHERE id=1 AND revision=?")
        .bind(input.receive).bind(input.mode).bind(input.revision).execute(&mut *tx).await?;
    if result.rows_affected() == 0 {
        return Ok((
            StatusCode::CONFLICT,
            "Настройки уже изменились. Обновите страницу.",
        )
            .into_response());
    }
    tx.commit().await?;
    if input.receive == Some(false) {
        s.mesh.stop_search.notify_waiters();
        s.mesh.search.lock().await.take();
    }
    s.mesh.wake.notify_one();
    Ok(status(State(s.clone()), Query(View::default()))
        .await?
        .into_response())
}

pub(super) async fn guest(mut cmd: Command, input: Value) -> anyhow::Result<Value> {
    let mut child = cmd.stdin(Stdio::piped()).spawn()?;
    let mut stdin = child.stdin.take().context("missing stdin")?;
    stdin.write_all(&serde_json::to_vec(&input)?).await?;
    drop(stdin);
    let output = child.wait_with_output().await?;
    ensure!(output.status.success(), "community client failed");
    Ok(serde_json::from_slice(&output.stdout)?)
}

// These tokens are only for the local guest process. It allocates a separate
// public ID. Neither file IDs nor paths are part of the serialized snapshot.
pub(crate) async fn snapshot(db: &SqlitePool, mode: &str) -> anyhow::Result<Value> {
    if mode == "off" {
        return Ok(json!({"entries":[]}));
    }
    ensure!(
        matches!(mode, "all" | "selected"),
        "invalid publication mode"
    );
    const ELIGIBLE: &str =
        "(?='all' OR EXISTS(SELECT 1 FROM mesh_selected WHERE file_id=f.id AND stamp=f.stamp))";
    let mut tx = db.begin_with("BEGIN IMMEDIATE").await?;
    sqlx::query(&format!(
        "INSERT INTO mesh_publications(file_id)
        SELECT f.id FROM catalog_files f WHERE {ELIGIBLE}
        AND NOT EXISTS(SELECT 1 FROM mesh_publications p WHERE p.file_id=f.id)"
    ))
    .bind(mode)
    .execute(&mut *tx)
    .await?;
    let rows=sqlx::query_as::<_,(String,String,String,String,String,bool)>(&format!(
        "SELECT p.token,f.id,f.metadata,f.tags,f.path,
           coalesce(l.pins->>'$.title.source' IN ('manual','siftmesh') OR l.base->>'title' IS NOT NULL,0)
         FROM catalog_files f JOIN mesh_publications p ON p.file_id=f.id
         LEFT JOIN revision_layers l ON l.seq=(f.metadata->>'revision')
         WHERE {ELIGIBLE} ORDER BY f.id"))
        .bind(mode).fetch_all(&mut *tx).await?;
    let portraits: BTreeMap<String, String> =
        sqlx::query_as("SELECT artist,hash FROM artist_seeds WHERE approved=1 AND ready=1")
            .fetch_all(&mut *tx)
            .await?
            .into_iter()
            .collect();
    let mut links = BTreeMap::new();
    if !portraits.is_empty() {
        for track in crate::artists::collection(&mut tx).await? {
            // Never disclose a private roster, split credit or alias to the network.
            if let Some([a]) = track["artists"].as_array().map(Vec::as_slice)
                && let Some(hash) = a["key"].as_str().and_then(|k| portraits.get(k))
                && a["name"] == track["artist"]
            {
                links.insert(track["id"].as_str().unwrap().to_owned(), hash);
            }
        }
    }
    tx.commit().await?;
    let mut entries = Vec::with_capacity(rows.len());
    for (token, id, raw, original, path, chosen) in rows {
        let m: Value = serde_json::from_str(&raw)?;
        let tags: Value = serde_json::from_str(&original)?;
        let field = |k: &str| {
            if m["pathSources"][k].is_null() {
                m[k].as_str().unwrap_or_default().trim()
            } else {
                ""
            }
        };
        let year = field("date")
            .get(..4)
            .and_then(|v| v.parse::<u16>().ok())
            .filter(|n| *n >= 1000);
        // Existing scans predate titleFromFilename. Suppress ambiguous fallback
        // labels unless an explicit editor or provider supplied the title.
        let fallback = tags["titleFromFilename"].as_bool().unwrap_or_else(|| {
            Path::new(&path).file_stem().and_then(|v| v.to_str()) == tags["title"].as_str()
        });
        let title = if fallback && !chosen && m["title"] == tags["title"] {
            ""
        } else {
            field("title")
        };
        let mut entry = json!({"token":token,"card":{"artist":field("artist"),"album":field("album"),"title":title,"year":year}});
        if !field("artist").is_empty()
            && let Some(hash) = links.get(&id)
        {
            entry["portrait"] = json!(hash);
        }
        entries.push(entry);
    }
    Ok(json!({"entries":entries}))
}

// Only open community commands use these addresses. Never forward the
// server environment to the guest process or interpolate it into a shell.
async fn metadata_query(s: &Server, action: &str, query: Value) -> anyhow::Result<Value> {
    let mut cmd = command(&binary());
    cmd.arg(action).args(initial_peers()).env(
        "SIFTMESH_EDITION_POLICIES",
        serde_json::to_string(&policies(s).await?)?,
    );
    timeout(Duration::from_secs(20), guest(cmd, query)).await?
}

pub(crate) async fn edition(s: &Server, query: Value) -> Option<sideb_sdk::Edition> {
    if !settings(s).await.ok()?.1 {
        return None;
    }
    let mut reply = metadata_query(s, "community-edition", query).await.ok()?;
    serde_json::from_value(reply["edition"].take()).ok()
}

#[derive(Deserialize, serde::Serialize)]
#[serde(untagged, deny_unknown_fields)]
pub enum TrackQuery {
    Spotify {
        track_id: String,
    },
    Isrc {
        isrc: String,
    },
    Text {
        artist: String,
        title: String,
        seconds: Option<u32>,
    },
}

impl TrackQuery {
    fn valid(&self) -> bool {
        let text =
            |s: &str| !s.trim().is_empty() && s.len() <= 256 && !s.chars().any(char::is_control);
        match self {
            Self::Spotify { track_id } => {
                track_id.len() == 22 && track_id.bytes().all(|c| c.is_ascii_alphanumeric())
            }
            Self::Isrc { isrc } => {
                isrc.len() == 12
                    && isrc.bytes().enumerate().all(|(i, c)| match i {
                        0..=1 => c.is_ascii_uppercase(),
                        2..=4 => c.is_ascii_uppercase() || c.is_ascii_digit(),
                        _ => c.is_ascii_digit(),
                    })
            }
            Self::Text {
                artist,
                title,
                seconds,
            } => text(artist) && text(title) && *seconds != Some(0),
        }
    }

    fn matches(&self, row: &Value) -> bool {
        let field = |key: &str| row[key].as_str().unwrap_or_default().trim();
        let same = |a: &str, b: &str| a.trim().to_lowercase() == b.trim().to_lowercase();
        let id = field("track_id");
        !field("track_name").is_empty()
            && !field("artist_name").is_empty()
            && [
                "track_name",
                "artist_name",
                "album_name",
                "artist_genres",
                "isrc",
            ]
            .iter()
            .all(|k| {
                row[*k].is_null()
                    || row[*k]
                        .as_str()
                        .is_some_and(|s| s.len() <= 4096 && !s.chars().any(char::is_control))
            })
            && row["duration"].as_u64().is_some()
            && (row["release_year"].is_null()
                || row["release_year"]
                    .as_u64()
                    .is_some_and(|v| (1000..=9999).contains(&v)))
            && ["tempo", "energy"]
                .iter()
                .all(|k| row[*k].is_null() || row[*k].is_number())
            && id.len() == 22
            && id.bytes().all(|c| c.is_ascii_alphanumeric())
            && match self {
                Self::Spotify { track_id } => id == track_id,
                Self::Isrc { isrc } => field("isrc").replace('-', "").eq_ignore_ascii_case(isrc),
                Self::Text {
                    artist,
                    title,
                    seconds,
                } => {
                    same(artist, field("artist_name"))
                        && same(title, field("track_name"))
                        && seconds.is_none_or(|s| {
                            row["duration"]
                                .as_u64()
                                .is_some_and(|v| v.abs_diff(s.into()) <= 3)
                        })
                }
            }
    }
}

pub async fn track(State(s): State<App>, Json(q): Json<TrackQuery>) -> Result<Response> {
    if !settings(&s).await?.1 {
        return Ok((
            StatusCode::FORBIDDEN,
            "Включите «Искать в сообществе SiftMesh» в разделе «Сообщество».",
        )
            .into_response());
    }
    if !q.valid() {
        return Ok((
            StatusCode::BAD_REQUEST,
            "Проверьте исполнителя и название, ISRC или Spotify ID.",
        )
            .into_response());
    }
    let Ok(_guard) = s.mesh.reader.try_lock() else {
        return Ok((
            StatusCode::TOO_MANY_REQUESTS,
            "Дождитесь окончания поиска SiftMesh.",
        )
            .into_response());
    };
    let Ok(reply) = metadata_query(&s, "community-track", json!({"track":q})).await else {
        return Ok((
            StatusCode::SERVICE_UNAVAILABLE,
            "SiftMesh не вернул совпадений. Проверьте запрос или повторите позже.",
        )
            .into_response());
    };
    let result = &reply["track"];
    if result["source"] != "GD-Studio/embeat_45m_spotify_tracks"
        || result["license"] != "CC BY-NC 4.0"
        || !result["candidates"]
            .as_array()
            .is_some_and(|rows| (1..=20).contains(&rows.len()) && rows.iter().all(|r| q.matches(r)))
    {
        return Ok((
            StatusCode::BAD_GATEWAY,
            "Ответ SiftMesh не соответствует запросу.",
        )
            .into_response());
    }
    Ok(Json(reply).into_response())
}

#[cfg(unix)]
pub(crate) async fn metainfo(hash: &str) -> Option<Vec<u8>> {
    use base64::{Engine as _, engine::general_purpose::STANDARD};
    let mut cmd = command(&binary());
    cmd.args(["community-torrent", hash]).args(initial_peers());
    let out = timeout(Duration::from_secs(3), cmd.output())
        .await
        .ok()?
        .ok()?;
    if !out.status.success() || out.stdout.len() > 750_000 {
        return None;
    }
    let reply: Value = serde_json::from_slice(&out.stdout).ok()?;
    let data = STANDARD.decode(reply["metainfo"].as_str()?).ok()?;
    (data.len() <= 512 << 10).then_some(data)
}

pub(super) fn initial_peers() -> Vec<String> {
    std::env::var_os("SIDEB_SIFTMESH_PEERS")
        .map(|s| {
            s.to_string_lossy()
                .split_whitespace()
                .map(str::to_owned)
                .collect()
        })
        .unwrap_or_default()
}

// Only invalidate delivery receipts. The publisher still checks approval and signs each part.
pub(crate) async fn refresh_album(s: &Server, hash: &str) -> anyhow::Result<()> {
    use sqlx::{Connection, sqlite::SqliteConnectOptions};
    let path = s.data.join("community-originals.db");
    if !path.try_exists()? {
        return Ok(());
    }
    let _guard = s.mesh.sharing.lock().await;
    let mut db =
        sqlx::SqliteConnection::connect_with(&SqliteConnectOptions::new().filename(path)).await?;
    if sqlx::query_scalar::<_, bool>(
        "SELECT EXISTS(SELECT 1 FROM sqlite_schema WHERE name='album_destinations')",
    )
    .fetch_one(&mut db)
    .await?
    {
        sqlx::query("UPDATE album_destinations SET ack=0 WHERE hash=? AND ack=1 AND retry=0")
            .bind(hash)
            .execute(&mut db)
            .await?;
    }
    Ok(())
}

async fn sync(s: &Server, prev: &mut Option<(i64, i64)>) -> anyhow::Result<bool> {
    let _guard = s.mesh.sharing.lock().await;
    let (mode, _, revision, raw) = settings(s).await?;
    let db = s.data.join("community-originals.db");
    if mode == "off" && !db.try_exists()? {
        return Ok(false);
    }
    let prior: Value = serde_json::from_str(&raw)?;
    if mode == "off"
        && prev.is_some_and(|(r, _)| r == revision)
        && prior["originals"] == 0
        && prior["withdrawing"] == 0
        && prior["album_destinations"].as_u64().unwrap_or(0) == 0
        && prior["error"].is_null()
    {
        return Ok(false);
    }
    let version: i64 = sqlx::query_scalar("SELECT version FROM catalog_state WHERE id=1")
        .fetch_one(&s.db)
        .await?;
    let mut input = json!({});
    if *prev != Some((revision, version)) {
        input = snapshot(&s.db, &mode).await?;
    }
    let mut cmd = command(&binary());
    cmd.env(
        "SIFTMESH_LOCAL_AUTHOR_FILE",
        s.data.join("community-author.id"),
    )
    .env("SIFTMESH_CONTACTS", s.data.join("community-contacts.db"))
    .env("SIFTMESH_SIDEB_PORTRAITS", &s.data)
    .arg("community-sync")
    .arg(s.data.join("community-author.key"))
    .arg(&db)
    .args(initial_peers());
    let mut report = guest(cmd, input).await?;
    report["bytes"] = db.metadata()?.len().into();
    sqlx::query("UPDATE mesh_sharing SET report=? WHERE id=1")
        .bind(report.to_string())
        .execute(&s.db)
        .await?;
    *prev = Some((revision, version));
    Ok(report["busy"] == true)
}
pub fn start(s: App, restored: tokio::sync::oneshot::Receiver<()>) {
    tokio::spawn(async move {
        // Avoid withdrawing every offer while the first seed pass rebuilds ready flags.
        if settings(&s).await.is_ok_and(|v| v.0 != "off") {
            tokio::select! {
                _ = restored => {},
                _ = s.mesh.wake.notified() => {},
                _ = tokio::time::sleep(Duration::from_secs(90)) => {},
            }
        }
        let mut prev = None;
        loop {
            let delay = match timeout(Duration::from_secs(30), sync(&s, &mut prev)).await {
                Ok(Ok(true)) => 1100,
                Ok(Ok(false)) => 30000,
                _ => {
                    let _=sqlx::query("UPDATE mesh_sharing SET report=json_set(report,'$.error','sync_failed') WHERE id=1").execute(&s.db).await;
                    prev = None;
                    30000
                }
            };
            tokio::select! { _=s.mesh.wake.notified()=>{},_=tokio::time::sleep(Duration::from_millis(delay))=>{} }
        }
    });
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Trust {
    author: String,
    policy: String,
}
pub async fn trust(State(s): State<App>, Json(t): Json<Trust>) -> Result<Response> {
    if t.author.len() != 52
        || !t.author.starts_with("12D3KooW")
        || !t.author.bytes().all(|c| c.is_ascii_alphanumeric())
        || !matches!(t.policy.as_str(), "trusted" | "blocked" | "neutral")
    {
        return Ok(StatusCode::BAD_REQUEST.into_response());
    }
    if t.policy == "neutral" {
        sqlx::query("DELETE FROM mesh_trust WHERE author=?")
            .bind(&t.author)
            .execute(&s.db)
            .await?;
    } else {
        sqlx::query("INSERT OR REPLACE INTO mesh_trust VALUES(?,?)")
            .bind(&t.author)
            .bind(&t.policy)
            .execute(&s.db)
            .await?;
    }
    Ok(Json(policies(&s).await?).into_response())
}

fn rank(mut rows: Vec<Value>, policies: &BTreeMap<String, String>) -> Vec<Value> {
    rows.retain(|v| {
        v["author"]
            .as_str()
            .is_some_and(|id| policies.get(id).is_none_or(|p| p != "blocked"))
    });
    for v in &mut rows {
        v["trusted"] = policies
            .get(v["author"].as_str().unwrap())
            .is_some_and(|p| p == "trusted")
            .into();
    }
    rows.sort_by_key(|v| {
        (
            v["stale"] == true,
            v["appearance"]["torrent"].is_null(),
            v["trusted"] != true,
        )
    });
    let mut groups = BTreeMap::<Vec<String>, usize>::new();
    let mut hits = Vec::<Value>::new();
    for row in rows {
        let fields = &row["card"];
        let key = ["artist", "title", "album", "year"]
            .map(|k| {
                fields[k]
                    .as_str()
                    .map(str::to_owned)
                    .unwrap_or_else(|| fields[k].to_string())
                    .to_lowercase()
                    .replace('ё', "е")
                    .split(|c: char| !c.is_alphanumeric())
                    .filter(|s| !s.is_empty())
                    .collect::<Vec<_>>()
                    .join(" ")
            })
            .to_vec();
        let source =
            json!({"id":row["author"],"trusted":row["trusted"],"stale":row["stale"]==true});
        let publication = json!({"author":row["author"],"id":row["id"],"revision":row["revision"]});
        let i = *groups.entry(key).or_insert_with(|| {
            let i = hits.len();
            hits.push(row);
            hits[i]["authors"] = json!([]);
            hits[i]["publications"] = json!([]);
            i
        });
        hits[i]["publications"]
            .as_array_mut()
            .unwrap()
            .push(publication);
        let authors = hits[i]["authors"].as_array_mut().unwrap();
        if !authors.iter().any(|a| a["id"] == source["id"]) {
            authors.push(source)
        }
    }
    hits
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Search {
    text: String,
    track: Option<String>,
}
pub(super) async fn text_query(s: App, text: String) -> Result<Response> {
    search_response(s, Search { text, track: None }, true, false).await
}
pub async fn search(
    State(s): State<App>,
    headers: axum::http::HeaderMap,
    Json(q): Json<Search>,
) -> Result<Response> {
    let stream = headers
        .get("accept")
        .is_some_and(|v| v == "application/x-ndjson");
    search_response(s, q, false, stream).await
}
async fn search_response(s: App, q: Search, compact: bool, stream: bool) -> Result<Response> {
    if !settings(&s).await?.1 {
        return Ok((StatusCode::FORBIDDEN, "Поиск в сообществе выключен").into_response());
    }
    let text = q.text.trim();
    if text.len() > 192
        || text.chars().any(char::is_control)
        || text.chars().filter(|c| c.is_alphanumeric()).count() < 2
        || text
            .split(|c: char| !c.is_alphanumeric())
            .filter(|s| !s.is_empty())
            .count()
            > 12
    {
        return Ok((
            StatusCode::BAD_REQUEST,
            "Введите от двух букв или цифр, до 12 слов.",
        )
            .into_response());
    }
    let Ok(_guard) = timeout(Duration::from_secs(3), s.mesh.reader.clone().lock_owned()).await
    else {
        return Ok((
            StatusCode::TOO_MANY_REQUESTS,
            "SiftMesh занят. Повторите поиск через несколько секунд.",
        )
            .into_response());
    };
    let snap = if let Some(id) = q.track {
        let Some(t) = lookup_track(&s, &id).await? else {
            return Ok((StatusCode::CONFLICT, "Обновите библиотеку").into_response());
        };
        Some(t.snapshot)
    } else {
        None
    };
    let text = text.to_owned();
    let replicas = sqlx::query_scalar::<_, bool>("SELECT enabled FROM mesh_volunteer WHERE id=1")
        .fetch_one(&s.db)
        .await?;
    if stream {
        let output = async_stream::stream! {
            let _guard = _guard;
            let (tx, mut rx) = tokio::sync::mpsc::channel(1);
            let work = run_search(&s, &text, snap, replicas, false, Some(tx));
            tokio::pin!(work);
            loop {
                let (frame, done) = tokio::select! {
                    result = &mut work => (
                        result.unwrap_or_else(|_| json!({"error":"Поиск в сообществе недоступен"})),
                        true,
                    ),
                    Some(frame) = rx.recv() => (frame, false),
                };
                yield Ok::<_, std::convert::Infallible>(format!("{frame}\n"));
                if done { break }
            }
        };
        return Ok((
            [
                ("content-type", "application/x-ndjson"),
                ("cache-control", "no-store"),
            ],
            axum::body::Body::from_stream(output),
        )
            .into_response());
    }
    Ok(
        match run_search(&s, &text, snap, replicas, compact, None).await {
            Ok(v) => Json(v).into_response(),
            Err(_) => (
                StatusCode::SERVICE_UNAVAILABLE,
                "Поиск в сообществе недоступен",
            )
                .into_response(),
        },
    )
}

pub(super) struct Reader {
    child: tokio::process::Child,
    input: tokio::process::ChildStdin,
    output: tokio::io::Lines<BufReader<tokio::process::ChildStdout>>,
    replicas: bool,
}

fn search_command(s: &Server, replicas: bool, action: &str) -> Command {
    let mut cmd = command(&binary());
    cmd.arg(action)
        .args(initial_peers())
        .env("SIFTMESH_CONTACTS", s.data.join("community-contacts.db"));
    if replicas {
        cmd.env(
            "SIFTMESH_REPLICA_DB",
            s.data.join("siftmesh-community/replicas.db"),
        );
    }
    cmd
}

impl Reader {
    async fn start(s: &Server, replicas: bool) -> anyhow::Result<Self> {
        let mut child = search_command(s, replicas, "community-reader")
            .stdin(Stdio::piped())
            .spawn()?;
        let input = child.stdin.take().context("missing input")?;
        let mut output = BufReader::new(child.stdout.take().context("missing output")?).lines();
        ensure!(
            output.next_line().await?.as_deref() == Some(r#"{"reader":1}"#),
            "unsupported reader"
        );
        Ok(Self {
            child,
            input,
            output,
            replicas,
        })
    }
}

// A cancelled or timed-out request drops its child. Only a complete reply
// returns it to the slot, so a late frame cannot enter the next search.
async fn run_search(
    s: &Server,
    text: &str,
    snap: Option<Snapshot>,
    replicas: bool,
    compact: bool,
    preview: Option<tokio::sync::mpsc::Sender<Value>>,
) -> anyhow::Result<Value> {
    let stop = s.mesh.stop_search.notified();
    let work = async {
        // The reader guard already serializes requests. Never block opt-out on network I/O.
        let reader = s.mesh.search.lock().await.take();
        ensure!(settings(s).await?.1, "search disabled");
        let mut reader = reader.filter(|r| r.replicas == replicas);
        if reader
            .as_mut()
            .is_none_or(|r| !matches!(r.child.try_wait(), Ok(None)))
        {
            reader = timeout(Duration::from_secs(2), Reader::start(s, replicas))
                .await
                .ok()
                .and_then(|result| result.ok());
        }
        let input = json!({"text":text});
        let reply = if let Some(mut reader) = reader {
            reader
                .input
                .write_all(format!("{input}\n").as_bytes())
                .await?;
            loop {
                let line = reader
                    .output
                    .next_line()
                    .await?
                    .context("reader disconnected")?;
                let frame: Value = serde_json::from_str(&line)?;
                ensure!(frame.get("error").is_none(), "reader error");
                if frame.get("preview").is_none() {
                    let mut slot = s.mesh.search.lock().await;
                    ensure!(settings(s).await?.1, "search disabled");
                    slot.replace(reader);
                    break frame;
                }
                if let Some(tx) = &preview {
                    let data = ranked_response(s, text, frame, None, false).await?;
                    if data["hits"].as_array().is_some_and(|v| !v.is_empty()) {
                        let _ = tx.try_send(data);
                    }
                }
            }
        } else {
            // Older external SiftMesh binaries support only one request per process.
            guest(
                search_command(s, replicas, "community-search-sources"),
                input,
            )
            .await?
        };
        ranked_response(s, text, reply, snap, compact).await
    };
    tokio::select! {
        biased;
        _ = stop => anyhow::bail!("search disabled"),
        result = timeout(Duration::from_secs(15), work) => result?,
    }
}

async fn ranked_response(
    s: &Server,
    text: &str,
    mut reply: Value,
    snap: Option<Snapshot>,
    compact: bool,
) -> anyhow::Result<Value> {
    let preview = reply.get("preview").cloned();
    let mut hits = rank(
        serde_json::from_value(reply["hits"].take())?,
        &policies(s).await?,
    );
    if compact {
        let hits: Vec<_> = hits
            .iter()
            .map(|h| json!({"id":h["id"],"fields":h["card"],"sources":[h["author"]]}))
            .collect();
        return Ok(json!({"hits":hits,"partial":reply["partial"]}));
    }
    // Keep an exact artist ahead of incidental title and album matches,
    // preserving the trust and freshness ranking within each group.
    let name = text.to_lowercase().replace('ё', "е");
    hits.sort_by_cached_key(|hit| {
        let artist = hit["card"]["artist"]
            .as_str()
            .unwrap_or("")
            .trim()
            .to_lowercase()
            .replace('ё', "е");
        if artist == name {
            0
        } else if artist.contains(&name) {
            1
        } else {
            2
        }
    });
    if let Some(kind) = preview {
        return Ok(json!({"hits":hits,"preview":kind,"partial":true,"direct":true}));
    }
    #[cfg(unix)]
    for hit in &mut hits {
        if hit["stale"] != true {
            if let Some(hash) = crate::albums::portraits::register(hit).await {
                hit["portrait"] = hash.into();
            }
            if let Some(mut track) = crate::albums::community::register(hit, "").await {
                if hit["portrait"].is_string() {
                    track["portrait"] = hit["portrait"].clone();
                }
                hit["playable"] = track;
            }
        }
    }
    Ok(json!({
        "hits":hits, "snapshot":snap, "partial":reply["partial"],
        "direct":reply["direct"] == true, "stale":reply["stale"] == true,
        "holders":reply["holders"],
        "routing":reply["routing"],
        "index_pages":reply["index_pages"].as_u64().unwrap_or(0)
    }))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn track_search_checks_scope_and_results() {
        let q = |v| serde_json::from_value::<TrackQuery>(v);
        assert!(q(json!({"track_id":"2plbrEY59IikOBgBGLjaoe","path":"/private"})).is_err());
        assert!(!q(json!({"isrc":"bad"})).unwrap().valid());
        let row = json!({"artist_name":"Тест","track_name":"Песня","track_id":"2plbrEY59IikOBgBGLjaoe","duration":120,"isrc":"USUM72409273"});
        for v in [
            json!({"artist":"тест","title":"Песня","seconds":123}),
            json!({"isrc":"USUM72409273"}),
            json!({"track_id":row["track_id"]}),
        ] {
            let query = q(v).unwrap();
            assert!(query.valid() && query.matches(&row));
        }
        assert!(
            !q(json!({"artist":"Тест","title":"Песня","seconds":124}))
                .unwrap()
                .matches(&row)
        );
        assert!(!q(json!({"isrc":"USUM72409274"})).unwrap().matches(&row));
    }
    #[test]
    fn trust_before_grouping() {
        let hit = |author: &str, title: &str| json!({"author":author,"card":{"artist":"a","album":"b","title":title,"year":2024}});
        let rows = vec![
            hit("b", "Еж"),
            hit("x", "Ёж"),
            hit("a", "ЁЖ!"),
            hit("c", "ёж"),
            hit("c", "Ёж"),
        ];
        let out = rank(
            rows,
            &BTreeMap::from([
                ("x".into(), "blocked".into()),
                ("a".into(), "trusted".into()),
            ]),
        );
        assert_eq!(out.len(), 1);
        assert_eq!(out[0]["author"], "a");
        assert_eq!(out[0]["authors"].as_array().unwrap().len(), 3);
        assert_eq!(out[0]["publications"].as_array().unwrap().len(), 4);
        let mut audio = hit("b", "Еж");
        audio["appearance"] = json!({"torrent":{"variants":[]}});
        assert_eq!(
            rank(vec![hit("a", "ЁЖ"), audio], &BTreeMap::new())[0]["author"],
            "b"
        );
    }
}

#[cfg(test)]
mod publication_tests {
    use super::*;
    #[tokio::test]
    async fn private_handles_follow_files_across_edits_and_consent() -> anyhow::Result<()> {
        let db = SqlitePool::connect("sqlite::memory:").await?;
        catalog::init(&db).await?;
        let tags = json!({"artist":"Group","title":"First","album":"Album","date":"2020-03-01","genre":"private-genre","recording":"private-recording"});
        for id in ["private-id-A", "private-id-B"] {
            sqlx::query("INSERT INTO files(id,path,stamp,tags) VALUES(?,?,'v1',?)")
                .bind(id)
                .bind(format!("/private-path/{id}.flac"))
                .bind(tags.to_string())
                .execute(&db)
                .await?;
        }
        let a = snapshot(&db, "all").await?;
        assert!(!a.to_string().contains("private"));
        assert_eq!(
            a["entries"][0]["card"],
            json!({"artist":"Group","title":"First","album":"Album","year":2020})
        );
        let token = &a["entries"][0]["token"];
        assert_eq!(token.as_str().unwrap().len(), 32);
        assert_ne!(token, &a["entries"][1]["token"]);
        assert_eq!(snapshot(&db, "off").await?, json!({"entries":[]}));
        sqlx::query("INSERT INTO mesh_selected VALUES('private-id-A','v1')")
            .execute(&db)
            .await?;
        let mut tx = db.begin_with("BEGIN IMMEDIATE").await?;
        assert_eq!(
            metadata::write(
                &mut tx,
                "private-id-A",
                Some(0),
                "manual",
                &json!({"title":"Edited","artist":"Renamed"})
            )
            .await?,
            StatusCode::NO_CONTENT
        );
        tx.commit().await?;
        let b = snapshot(&db, "selected").await?;
        assert_eq!(b["entries"].as_array().unwrap().len(), 1);
        assert_eq!(&b["entries"][0]["token"], token);
        assert_eq!(b["entries"][0]["card"]["title"], "Edited");
        sqlx::query("UPDATE files SET stamp='v2',available=0 WHERE id='private-id-A'")
            .execute(&db)
            .await?;
        assert_eq!(
            snapshot(&db, "all").await?["entries"]
                .as_array()
                .unwrap()
                .len(),
            1
        );
        sqlx::query("UPDATE files SET available=1")
            .execute(&db)
            .await?;
        assert_eq!(snapshot(&db, "selected").await?, json!({"entries":[]}));
        assert_eq!(&snapshot(&db, "all").await?["entries"][0]["token"], token);
        Ok(())
    }

    #[tokio::test]
    async fn display_fallback_is_not_published() -> anyhow::Result<()> {
        let db = SqlitePool::connect("sqlite::memory:").await?;
        catalog::init(&db).await?;
        sqlx::query("INSERT INTO files(id,path,stamp,tags) VALUES('a','/tmp/private.flac','v1',?)")
            .bind(json!({"title":"private","artist":"Band","album":"Demo"}).to_string())
            .execute(&db)
            .await?;
        assert!(!snapshot(&db, "all").await?.to_string().contains("private"));
        sqlx::query("UPDATE files SET tags=json_set(tags,'$.titleFromFilename',json('true'))")
            .execute(&db)
            .await?;
        assert!(!snapshot(&db, "all").await?.to_string().contains("private"));
        sqlx::query("UPDATE files SET tags=json_set(tags,'$.pathSources',json(?))")
            .bind(r#"{"artist":"folder","album":"folder","title":"filename"}"#)
            .execute(&db)
            .await?;
        let card = snapshot(&db, "all").await?["entries"][0]["card"].clone();
        assert_eq!(card["artist"], "");
        assert_eq!(card["album"], "");
        let mut tx = db.begin_with("BEGIN IMMEDIATE").await?;
        metadata::write(&mut tx, "a", Some(0), "manual", &json!({"title":"Public"})).await?;
        tx.commit().await?;
        assert_eq!(
            snapshot(&db, "all").await?["entries"][0]["card"]["title"],
            "Public"
        );
        Ok(())
    }
}

#[tokio::test]
async fn map_only_exposes_recent_contacts_in_the_current_network() {
    use sqlx::{Connection, sqlite::SqliteConnectOptions};
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("neighbors.db");
    assert!(neighbors(&path, false).await.is_err());
    assert!(!path.exists());
    let mut db = sqlx::SqliteConnection::connect_with(
        &SqliteConnectOptions::new()
            .filename(&path)
            .create_if_missing(true),
    )
    .await
    .unwrap();
    sqlx::raw_sql(
        "CREATE TABLE routes(scope TEXT,peer TEXT,endpoint TEXT,seen INTEGER);
        CREATE TABLE via(peer TEXT,relay TEXT);
        INSERT INTO via VALUES('a','relay');
        INSERT INTO routes VALUES
        ('neighbors/false','a','private',unixepoch()*1000),
        ('neighbors/false','old','private',unixepoch()*1000-121000),
        ('neighbors/false','future','private',unixepoch()*1000+60000),
        ('neighbors/true','local','private',unixepoch()*1000);",
    )
    .execute(&mut db)
    .await
    .unwrap();
    let rows = neighbors(&path, false).await.unwrap();
    assert_eq!(rows.len(), 1);
    assert_eq!(
        rows[0],
        json!({"peer":"a","relay":"relay","seen":rows[0]["seen"]})
    );
}
