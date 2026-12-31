//! SideB owns media paths and revisions. The SiftMesh subprocess receives only
//! recording evidence or explicitly requested searches.
use super::*;
pub mod community;
pub(crate) mod community_audio;
pub mod recordings;
pub mod volunteer;
use anyhow::{Context, ensure};
use serde::Deserialize;
use std::{
    collections::{BTreeMap, HashSet},
    path::Path,
    process::Stdio,
    time::Duration,
};
use tokio::{
    io::{AsyncBufReadExt, AsyncWriteExt, BufReader},
    process::Command,
    time::timeout,
};

#[derive(Default)]
pub struct Service {
    progress: Mutex<Progress>,
    recordings: Mutex<Option<recordings::Reader>>,
    reader: Arc<Mutex<()>>,
    search: Mutex<Option<community::Reader>>,
    stop_search: tokio::sync::Notify,
    sharing: Mutex<()>,
    pub(super) wake: tokio::sync::Notify,
}
#[derive(Default, serde::Serialize)]
struct Progress {
    running: bool,
    done: usize,
    total: usize,
    fingerprints: usize,
    indexed: usize,
    error: Option<String>,
    pairs: Option<Vec<Value>>,
    snapshots: BTreeMap<String, Snapshot>,
}
#[derive(serde::Serialize, Deserialize, Clone)]
#[serde(deny_unknown_fields)]
struct Snapshot {
    stamp: String,
    revision: i64,
}
struct Track {
    id: String,
    path: PathBuf,
    meta: Value,
    snapshot: Snapshot,
}
type Row = (String, String, String, String);
impl Track {
    fn parse((id, path, stamp, raw): Row) -> anyhow::Result<Self> {
        let meta: Value = serde_json::from_str(&raw)?;
        let revision = meta["revision"].as_i64().context("missing revision")?;
        Ok(Self {
            id,
            path: path.into(),
            meta,
            snapshot: Snapshot { stamp, revision },
        })
    }
}
fn setting(key: &str) -> Option<PathBuf> {
    env::var_os(key)
        .filter(|s| !s.is_empty())
        .map(PathBuf::from)
}
fn binary() -> PathBuf {
    setting("SIDEB_SIFTMESH_BIN").unwrap_or_else(|| {
        let dev = PathBuf::from("../SiftMesh/target/debug/siftmesh-node");
        if dev.is_file() {
            dev
        } else {
            "siftmesh-node".into()
        }
    })
}
fn fpcalc(s: &Server) -> PathBuf {
    setting("SIDEB_FPCALC").unwrap_or_else(|| {
        let local = s.data.join("bin/fpcalc");
        if local.is_file() {
            local
        } else {
            "fpcalc".into()
        }
    })
}
fn available(bin: &Path) -> bool {
    if bin.components().count() > 1 {
        return bin.is_file();
    }
    env::split_paths(&env::var_os("PATH").unwrap_or_default()).any(|p| p.join(bin).is_file())
}
fn command(bin: &Path) -> Command {
    let mut cmd = Command::new(bin);
    cmd.env_clear()
        .env("PATH", env::var_os("PATH").unwrap_or_default())
        .kill_on_drop(true)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null());
    cmd
}
fn external(value: &str) -> Option<(&'static str, String)> {
    if let Some((source, id)) = value.split_once(':') {
        let provider = match source {
            "deezer" => "deezer",
            "itunes" => "itunes",
            _ => return None,
        };
        let n = id.parse::<u64>().ok()?;
        return (n > 0 && n.to_string() == id).then(|| (provider, id.to_owned()));
    }
    let id = uuid::Uuid::try_parse(value).ok()?;
    (!id.is_nil() && id.to_string().eq_ignore_ascii_case(value))
        .then(|| ("musicbrainz", id.to_string()))
}
fn current(t: &Track) -> bool {
    cue::current(&t.path, &t.snapshot.stamp)
}
async fn fingerprint(s: &Server, t: &Track) -> anyhow::Result<Option<Value>> {
    if let Some(frames) = sqlx::query_scalar::<_, String>(
        "SELECT frames FROM mesh_prints WHERE file_id=? AND stamp=?",
    )
    .bind(&t.id)
    .bind(&t.snapshot.stamp)
    .fetch_optional(&s.db)
    .await?
    {
        return Ok(Some(serde_json::from_str(&frames)?));
    }
    let bin = fpcalc(s);
    if !available(&bin) {
        return Ok(None);
    }
    let mut cmd = command(&bin);
    cmd.args(["-algorithm", "2", "-length", "120", "-raw", "-json"]);
    let mut excerpt = None;
    if cue::source(&t.path) != t.path {
        let tmp = tempfile::NamedTempFile::new()?;
        let mut decode = command(Path::new("ffmpeg"));
        // The homelab release bundles FFmpeg libraries outside the system search path.
        if let Some(libs) = env::var_os("LD_LIBRARY_PATH") {
            decode.env("LD_LIBRARY_PATH", libs);
        }
        decode.args([
            "-nostdin",
            "-v",
            "error",
            "-y",
            "-protocol_whitelist",
            "file",
            "-format_whitelist",
            "flac,wav,ape,wv",
        ]);
        let status = timeout(
            Duration::from_secs(30),
            cue::input(&mut decode, &t.path, 0.)
                .args(["-vn", "-t", "121", "-map_metadata", "-1", "-f", "wav"])
                .arg(tmp.path())
                .status(),
        )
        .await??;
        ensure!(status.success(), "CUE fingerprint decode failed");
        cmd.arg(tmp.path());
        excerpt = Some(tmp);
    } else {
        cmd.arg(&t.path);
    }
    let Ok(Ok(out)) = timeout(Duration::from_secs(30), cmd.output()).await else {
        return Ok(None);
    };
    drop(excerpt);
    #[derive(Deserialize)]
    struct Print {
        fingerprint: Vec<u32>,
    }
    let Ok(Print { mut fingerprint }) = serde_json::from_slice(&out.stdout) else {
        return Ok(None);
    };
    fingerprint.truncate(900);
    if fingerprint.len() < 894
        || fingerprint[24..874].iter().collect::<HashSet<_>>().len() < 64
        || !current(t)
    {
        return Ok(None);
    }
    let frames = json!(fingerprint);
    sqlx::query("INSERT OR REPLACE INTO mesh_prints(file_id,stamp,frames) SELECT id,stamp,? FROM files WHERE id=? AND stamp=? AND available=1")
        .bind(frames.to_string()).bind(&t.id).bind(&t.snapshot.stamp).execute(&s.db).await?;
    Ok(Some(frames))
}
async fn evidence(s: &Server, t: &Track) -> anyhow::Result<Option<Value>> {
    let ms = (t.meta["duration"].as_f64().unwrap_or_default() * 1000.).round() as u64;
    if ms == 0 || !current(t) {
        return Ok(None);
    }
    let mut probe = json!({"duration_ms":ms});
    if let Some((provider, id)) = external(t.meta["recording"].as_str().unwrap_or_default()) {
        probe["external_ids"] = json!({(provider):id});
    }
    if ms >= 110000
        && let Some(frames) = fingerprint(s, t).await?
    {
        probe["chromaprint_v2"] = frames;
    }
    if probe.get("external_ids").is_none() && probe.get("chromaprint_v2").is_none() {
        return Ok(None);
    }
    let title = t.meta["title"].as_str().unwrap_or_default().to_lowercase();
    let markers = title
        .split(|c: char| !c.is_alphanumeric())
        .filter(|v| {
            matches!(
                *v,
                "live"
                    | "remix"
                    | "edit"
                    | "instrumental"
                    | "demo"
                    | "acoustic"
                    | "remaster"
                    | "remastered"
                    | "концерт"
                    | "концертная"
                    | "ремикс"
                    | "акустика"
                    | "демо"
            )
        })
        .collect::<std::collections::BTreeSet<_>>();
    if !markers.is_empty() {
        probe["version"] = json!(markers.into_iter().collect::<Vec<_>>().join(" "));
    }
    Ok(Some(probe))
}
pub(super) async fn matching_pairs(s: &Server) -> HashSet<(String, String)> {
    let p = s.mesh.progress.lock().await;
    p.pairs
        .iter()
        .flatten()
        .filter(|v| v["status"] == "match")
        .filter_map(|v| {
            let a = v["left"].as_str()?;
            let b = v["right"].as_str()?;
            Some((a.min(b).to_owned(), a.max(b).to_owned()))
        })
        .collect()
}
pub async fn status(State(s): State<App>) -> Json<Value> {
    let mut report = json!(*s.mesh.progress.lock().await);
    report["engine"] = json!(available(&binary()));
    report["recordings"] = json!(recordings::installed());
    report["audio"] = json!(available(&fpcalc(&s)));
    report["network"] = json!(
        community_audio::enabled()
            || setting("SIDEB_MESH_SOCKET").is_some()
            || setting("SIDEB_SIFTMESH_DIR").is_some_and(|p| {
                ["config.json", "schema.json", "reader.key"]
                    .iter()
                    .all(|f| p.join(f).is_file())
            })
    );
    Json(report)
}
pub async fn scan(State(s): State<App>) -> StatusCode {
    let mut p = s.mesh.progress.lock().await;
    if p.running {
        return StatusCode::ACCEPTED;
    }
    *p = Progress {
        running: true,
        ..Default::default()
    };
    drop(p);
    tokio::spawn(async move {
        let result = inspect(&s).await;
        let mut p = s.mesh.progress.lock().await;
        p.running = false;
        match result {
            Ok(rows) => p.pairs = Some(rows),
            Err(err) => {
                eprintln!("SiftMesh: {err:#}");
                p.error=Some("Не удалось проверить библиотеку. Проверьте версию siftmesh-node и журнал SideB.".into())
            }
        }
    });
    StatusCode::ACCEPTED
}
async fn inspect(s: &App) -> anyhow::Result<Vec<Value>> {
    ensure!(available(&binary()), "missing siftmesh-node");
    let rows =
        sqlx::query_as::<_, Row>("SELECT id,path,stamp,metadata FROM catalog_files ORDER BY id")
            .fetch_all(&s.db)
            .await?;
    s.mesh.progress.lock().await.total = rows.len();
    let mut pending = tokio::task::JoinSet::new();
    let mut rows = rows.into_iter();
    let mut docs = vec![];
    let mut snapshots = BTreeMap::new();
    loop {
        while pending.len() < 3 {
            let Some(row) = rows.next() else { break };
            let t = Track::parse(row)?;
            let app = s.clone();
            pending.spawn(async move {
                let probe = evidence(&app, &t).await?;
                Ok::<_, anyhow::Error>((t, probe))
            });
        }
        let Some(result) = pending.join_next().await else {
            break;
        };
        let (t, probe) = result??;
        let mut p = s.mesh.progress.lock().await;
        p.done += 1;
        if let Some(recording) = probe {
            p.fingerprints += usize::from(recording.get("chromaprint_v2").is_some());
            p.indexed += 1;
            docs.push(json!({"id":t.id,"revision":1,"fields":{"title":t.meta["title"]},"recording":recording}));
            snapshots.insert(t.id, t.snapshot);
        }
    }
    let input = serde_json::to_vec(&docs)?;
    drop(docs);
    let mut child = command(&binary())
        .arg("duplicates")
        .stdin(Stdio::piped())
        .spawn()?;
    let out = timeout(Duration::from_secs(120), async move {
        child
            .stdin
            .take()
            .context("no stdin")?
            .write_all(&input)
            .await?;
        child.wait_with_output().await.map_err(anyhow::Error::from)
    })
    .await??;
    ensure!(out.status.success(), "duplicates failed");
    let pairs: Vec<Value> = serde_json::from_slice(&out.stdout)?;
    let used: HashSet<_> = pairs
        .iter()
        .flat_map(|x| [x["left"].as_str(), x["right"].as_str()])
        .flatten()
        .collect();
    snapshots.retain(|id, _| used.contains(id.as_str()));
    s.mesh.progress.lock().await.snapshots = snapshots;
    Ok(pairs)
}

const SPACE: &str = "clap-music-3windows-v1";
// Exact cache format produced by research/build_lab.py, NumPy v1 C-order f32.
fn embedding(bytes: &[u8]) -> Option<Vec<f32>> {
    if !bytes.starts_with(b"\x93NUMPY\x01\x00") {
        return None;
    }
    let end = 10 + u16::from_le_bytes(bytes.get(8..10)?.try_into().ok()?) as usize;
    let header = std::str::from_utf8(bytes.get(10..end)?).ok()?;
    let data = bytes.get(end..)?;
    if !header.contains("'descr': '<f4'")
        || !header.contains("'fortran_order': False")
        || !header.contains("'shape': (3, 512)")
        || data.len() != 3 * 512 * 4
    {
        return None;
    }
    let mut mean = vec![0f32; 512];
    for frame in data.chunks_exact(512 * 4) {
        let v: Vec<_> = frame
            .chunks_exact(4)
            .map(|b| f32::from_le_bytes(b.try_into().unwrap()))
            .collect();
        let norm = v.iter().map(|x| x * x).sum::<f32>().sqrt();
        if !norm.is_finite() || norm == 0. {
            return None;
        }
        for (sum, x) in mean.iter_mut().zip(v) {
            *sum += x / norm / 3.;
        }
    }
    mean.iter().any(|&v| v != 0.).then_some(mean)
}

async fn vector(s: &Server, t: &Track) -> Option<Vec<f32>> {
    use sha2::{Digest, Sha256};
    let hash = Sha256::digest(format!("{}:{}", t.id, t.snapshot.stamp));
    let path = s
        .data
        .join("features-v1-clap")
        .join(format!("{hash:x}.npy"));
    if tokio::fs::metadata(&path).await.ok()?.len() > 8192 {
        return None;
    }
    embedding(&tokio::fs::read(path).await.ok()?)
}

#[derive(Deserialize)]
#[serde(tag = "mode", rename_all = "snake_case", deny_unknown_fields)]
pub enum Lookup {
    Identify { id: String },
    Similar { id: String },
    Text { text: String },
}

// The private publisher owns its key and database. SideB only has a query socket.
#[cfg(unix)]
pub(super) async fn local_node(socket: &Path, request: &Value) -> anyhow::Result<Value> {
    use tokio::io::AsyncReadExt;
    let mut stream = tokio::net::UnixStream::connect(socket).await?;
    let mut line = serde_json::to_vec(request)?;
    ensure!(line.len() < 65536, "node request too large");
    line.push(b'\n');
    stream.write_all(&line).await?;
    let mut response = Vec::new();
    stream.take(2 << 20).read_to_end(&mut response).await?;
    let result: Value = serde_json::from_slice(&response)?;
    ensure!(result.get("error").is_none(), "node rejected query");
    Ok(result)
}

#[cfg(not(unix))]
pub(super) async fn local_node(_: &Path, _: &Value) -> anyhow::Result<Value> {
    anyhow::bail!("publisher sockets require Unix")
}

pub async fn topology() -> Response {
    let Some(socket) = setting("SIDEB_MESH_SOCKET") else {
        return Json(json!({"configured":false})).into_response();
    };
    match timeout(
        Duration::from_secs(8),
        local_node(&socket, &json!({"op":"topology"})),
    )
    .await
    {
        Ok(Ok(mut reply)) => {
            reply["albums"] = json!(matches!(
                env::var("SIDEB_ALBUM_SOURCE").as_deref(),
                Ok("nas" | "mac")
            ));
            Json(reply).into_response()
        }
        _ => (
            StatusCode::SERVICE_UNAVAILABLE,
            "Нет ответа от локального узла SiftMesh",
        )
            .into_response(),
    }
}

async fn reader(dir: &Path, request: &Value) -> anyhow::Result<Value> {
    let mut child = command(&binary())
        .arg("reader")
        .arg(dir.join("reader.key"))
        .arg(":memory:")
        .arg(dir.join("schema.json"))
        .arg(dir.join("config.json"))
        .stdin(Stdio::piped())
        .spawn()?;
    let mut input = child.stdin.take().context("missing stdin")?;
    let mut output = BufReader::new(child.stdout.take().context("missing stdout")?).lines();
    let hello: Value = serde_json::from_str(&output.next_line().await?.context("no reader")?)?;
    ensure!(hello["ready"] == true, "node not ready");
    // A cold reader needs time to discover providers. Retry incomplete coverage only.
    let mut line = serde_json::to_vec(request)?;
    line.push(b'\n');
    let mut result;
    for attempt in 0..=6 {
        input.write_all(&line).await?;
        result =
            serde_json::from_str::<Value>(&output.next_line().await?.context("reader closed")?)?;
        ensure!(result.get("error").is_none(), "node rejected query");
        if attempt == 6 || (result["partial"] != true && result["status"] != "partial") {
            drop(input);
            child.wait().await?;
            return Ok(result);
        }
        tokio::time::sleep(Duration::from_millis(450)).await;
    }
    unreachable!()
}

async fn lookup_track(s: &Server, id: &str) -> anyhow::Result<Option<Track>> {
    let row =
        sqlx::query_as::<_, Row>("SELECT id,path,stamp,metadata FROM catalog_files WHERE id=?")
            .bind(id)
            .fetch_optional(&s.db)
            .await?;
    Ok(row.map(Track::parse).transpose()?.filter(current))
}
pub async fn query(State(s): State<App>, Json(lookup): Json<Lookup>) -> Result<Response> {
    if community_audio::enabled() {
        if let Lookup::Text { text } = lookup {
            return community::text_query(s, text).await;
        }
        let Ok(_lock) = s.mesh.reader.try_lock() else {
            return Ok(StatusCode::TOO_MANY_REQUESTS.into_response());
        };
        let identify = matches!(lookup, Lookup::Identify { .. });
        if let Lookup::Identify { id } | Lookup::Similar { id } = lookup {
            return Ok(community_audio::query(&s, &id, identify, false).await?);
        }
    }
    let socket = setting("SIDEB_MESH_SOCKET");
    let Some(dir) = socket.clone().or_else(|| setting("SIDEB_SIFTMESH_DIR")) else {
        return Ok((
            StatusCode::SERVICE_UNAVAILABLE,
            "Сеть SiftMesh не настроена",
        )
            .into_response());
    };
    let Ok(_lock) = s.mesh.reader.try_lock() else {
        return Ok((StatusCode::TOO_MANY_REQUESTS, "Уже идёт запрос к SiftMesh").into_response());
    };
    let mut snapshot = None;
    let request = match lookup {
        Lookup::Text { ref text } => {
            if text.trim().is_empty() || text.len() > 512 {
                return Ok(StatusCode::BAD_REQUEST.into_response());
            }
            json!({"op":"search","query":{"text":{"value":text.trim(),"mode":"fuzzy"},"limit":25}})
        }
        Lookup::Identify { ref id } | Lookup::Similar { ref id } => {
            let Some(t) = lookup_track(&s, id).await? else {
                return Ok(
                    (StatusCode::CONFLICT, "Файл изменился. Обновите библиотеку.").into_response(),
                );
            };
            snapshot = Some(t.snapshot.clone());
            if matches!(lookup, Lookup::Identify { .. }) {
                let Some(probe) = evidence(&s, &t).await? else {
                    return Ok((StatusCode::UNPROCESSABLE_ENTITY,"Нет ID записи или подходящего отпечатка. Проверьте fpcalc и длительность файла.").into_response());
                };
                json!({"op":"identify","probe":probe})
            } else {
                let Some(v) = vector(&s, &t).await else {
                    return Ok((
                        StatusCode::UNPROCESSABLE_ENTITY,
                        "Для трека нет вектора CLAP. Запустите локальный анализ музыки.",
                    )
                        .into_response());
                };
                json!({"op":"search","query":{"similar":{"space":SPACE,"target":{"vector":v}},"limit":20}})
            }
        }
    };
    let query_node = async {
        if let Some(socket) = socket {
            let mut request = request;
            if let Lookup::Identify { id } | Lookup::Similar { id } = &lookup {
                use sha2::{Digest, Sha256};
                request["local_hash"] =
                    json!(&format!("{:x}", Sha256::digest(id.as_bytes()))[..32]);
            }
            local_node(&socket, &request).await
        } else {
            reader(&dir, &request).await
        }
    };
    let mut result =
        match timeout(Duration::from_secs(22), query_node).await {
            Ok(Ok(value)) => value,
            _ => return Ok((
                StatusCode::BAD_GATEWAY,
                "Узел не ответил. Проверьте ключ, настройки сети и совместимость схемы SiftMesh.",
            )
                .into_response()),
        };
    result["snapshot"] = json!(snapshot);
    Ok(Json(result).into_response())
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Suggestion {
    id: String,
    snapshot: Snapshot,
    fields: BTreeMap<String, String>,
}

async fn save(db: &SqlitePool, t: &Track, change: &Suggestion) -> anyhow::Result<StatusCode> {
    if change.snapshot.stamp != t.snapshot.stamp || change.snapshot.revision != t.snapshot.revision
    {
        return Ok(StatusCode::CONFLICT);
    }
    if change.fields.is_empty()
        || change.fields.iter().any(|(k, v)| {
            !matches!(k.as_str(), "title" | "artist") || v.trim().is_empty() || v.len() > 1024
        })
    {
        return Ok(StatusCode::BAD_REQUEST);
    }
    let mut tx = db.begin_with("BEGIN IMMEDIATE").await?;
    let stamp: Option<String> =
        sqlx::query_scalar("SELECT stamp FROM files WHERE id=? AND available=1")
            .bind(&change.id)
            .fetch_optional(&mut *tx)
            .await?;
    if stamp.as_ref() != Some(&change.snapshot.stamp) {
        return Ok(StatusCode::CONFLICT);
    }
    let status = metadata::write(
        &mut tx,
        &change.id,
        Some(change.snapshot.revision),
        "siftmesh",
        &json!(change.fields),
    )
    .await?;
    if status == StatusCode::NO_CONTENT {
        tx.commit().await?
    }
    Ok(status)
}

pub async fn apply(State(s): State<App>, Json(change): Json<Suggestion>) -> Result<Response> {
    let status = if let Some(t) = lookup_track(&s, &change.id).await? {
        save(&s.db, &t, &change).await?
    } else {
        StatusCode::CONFLICT
    };
    Ok(match status {
        StatusCode::CONFLICT => (
            status,
            "Запись изменилась или поле закреплено вручную. Проверьте данные трека.",
        )
            .into_response(),
        StatusCode::BAD_REQUEST => (status, "Выберите название или исполнителя").into_response(),
        _ => status.into_response(),
    })
}

pub async fn automatic(s: &App, changed: bool) -> bool {
    let p = s.mesh.progress.lock().await;
    if p.running || !available(&binary()) || (!changed && p.error.is_none()) {
        return false;
    }
    drop(p);
    scan(State(s.clone())).await;
    true
}
pub async fn summary(s: &App) -> Value {
    let p = s.mesh.progress.lock().await;
    json!({"available":available(&binary()),"audio":available(&fpcalc(s)),"running":p.running,"done":p.done,"total":p.total,"pairs":p.pairs.as_ref().map(Vec::len),"error":p.error})
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_known_recording_ids() {
        let uuid = "D1B68EE1-1111-2222-3333-BE055CBA88AA";
        assert_eq!(external(uuid), Some(("musicbrainz", uuid.to_lowercase())));
        assert_eq!(external("itunes:213"), Some(("itunes", "213".into())));
        assert_eq!(external("deezer:24"), Some(("deezer", "24".into())));
        for bad in [
            "lastfm:123",
            "itunes:001",
            "deezer:0",
            "itunes:-1",
            "00000000-0000-0000-0000-000000000000",
        ] {
            assert_eq!(external(bad), None);
        }
    }

    #[test]
    fn clap_normalizes_windows_and_rejects_invalid_data() {
        let header = b"{'descr': '<f4', 'fortran_order': False, 'shape': (3, 512), }";
        let mut bytes = b"\x93NUMPY\x01\x00".to_vec();
        bytes.extend((header.len() as u16).to_le_bytes());
        bytes.extend(header);
        let offset = bytes.len();
        bytes.resize(offset + 3 * 512 * 4, 0);
        assert!(embedding(&bytes).is_none());
        for i in 0..3 {
            let start = offset + 4 * (i * 512 + i);
            bytes[start..start + 4].copy_from_slice(&(1.0 + i as f32).to_le_bytes());
        }
        assert_eq!(&embedding(&bytes).unwrap()[..3], &[1. / 3.; 3]);
        assert!(embedding(&bytes[..bytes.len() - 1]).is_none());
        bytes[offset..offset + 4].copy_from_slice(&f32::NAN.to_le_bytes());
        assert!(embedding(&bytes).is_none());
    }
}
