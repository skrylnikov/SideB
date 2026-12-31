use super::*;
use std::{
    sync::atomic::{AtomicUsize, Ordering},
    time::Duration,
};

#[derive(Clone, Copy, PartialEq, serde::Deserialize, serde::Serialize)]
pub struct Utp {
    fast_start: bool,
    hybrid: bool,
}

// Keep the job, publisher and streaming clients on the same settings until restart.
static ACTIVE_UTP: std::sync::OnceLock<Utp> = std::sync::OnceLock::new();

impl Default for Utp {
    fn default() -> Self {
        Self {
            fast_start: true,
            hybrid: false,
        }
    }
}

impl Utp {
    async fn load(db: &SqlitePool) -> sqlx::Result<Self> {
        let (fast_start, hybrid) =
            sqlx::query_as("SELECT fast_start,hybrid FROM utp_settings WHERE id=1")
                .fetch_one(db)
                .await?;
        Ok(Self { fast_start, hybrid })
    }

    pub async fn init(db: &SqlitePool) -> anyhow::Result<()> {
        let settings = Self::load(db).await?;
        ACTIVE_UTP.get_or_init(|| settings);
        Ok(())
    }

    pub fn apply(builder: ztorrent_rust::ClientBuilder) -> ztorrent_rust::ClientBuilder {
        let settings = ACTIVE_UTP.get().copied().unwrap_or_default();
        builder
            .utp_fast_start(settings.fast_start)
            .utp_hybrid(settings.hybrid)
    }
}

pub async fn settings(State(s): State<App>) -> Result<Json<Value>> {
    let saved = Utp::load(&s.db).await?;
    Ok(Json(
        json!({"settings":saved,"restart":saved != ACTIVE_UTP.get().copied().unwrap_or_default()}),
    ))
}

pub async fn configure(State(s): State<App>, Json(input): Json<Utp>) -> Result<Json<Value>> {
    sqlx::query("UPDATE utp_settings SET fast_start=?,hybrid=? WHERE id=1")
        .bind(input.fast_start)
        .bind(input.hybrid)
        .execute(&s.db)
        .await?;
    settings(State(s)).await
}

fn hash(uri: &str) -> Option<String> {
    let hash = uri
        .strip_prefix("magnet:?")?
        .split('&')
        .find_map(|p| p.strip_prefix("xt=urn:btih:"))?;
    (hash.len() == 40 && hash.bytes().all(|b| b.is_ascii_hexdigit()))
        .then(|| hash.to_ascii_lowercase())
}

#[derive(serde::Deserialize)]
pub struct Submission {
    magnet: String,
    authorized: bool,
    #[serde(default)]
    format: Option<String>,
    #[serde(default)]
    quality: Option<String>,
}
fn clean(value: Option<String>) -> String {
    value
        .unwrap_or_default()
        .chars()
        .filter(|c| !c.is_control())
        .take(120)
        .collect::<String>()
        .trim()
        .to_owned()
}
pub async fn add(State(s): State<App>, Json(input): Json<Submission>) -> Result<Response> {
    if !input.authorized {
        return Ok(StatusCode::FORBIDDEN.into_response());
    }
    let Some(id) = hash(input.magnet.trim()) else {
        return Ok((StatusCode::BAD_REQUEST, "Нужен magnet с 40-значным BTIH").into_response());
    };
    sqlx::query(
        "INSERT INTO jobs(id,source,status,format,quality) VALUES(?,?,'queued',?,?)
         ON CONFLICT(id) DO UPDATE SET source=excluded.source,
         status=CASE WHEN jobs.status='skipped' THEN 'queued' ELSE jobs.status END,
         progress=CASE WHEN jobs.status='skipped' THEN 0 ELSE jobs.progress END,
         format=CASE WHEN jobs.status='skipped' THEN excluded.format ELSE jobs.format END,
         quality=CASE WHEN jobs.status='skipped' THEN excluded.quality ELSE jobs.quality END
         WHERE jobs.status='skipped' OR (jobs.status IN ('paused','failed','queued')
             AND instr(jobs.source,'&tr=')=0 AND instr(excluded.source,'&tr=')>0)",
    )
    .bind(&id)
    .bind(ztorrent_rust::Client::download_magnet(
        &id,
        input.magnet.trim(),
    ))
    .bind(clean(input.format))
    .bind(clean(input.quality))
    .execute(&s.db)
    .await?;
    Ok(StatusCode::ACCEPTED.into_response())
}
#[derive(Default)]
pub(super) struct Live {
    data: Value,
    pause: Arc<tokio::sync::Notify>,
}

async fn checkpoint(s: &App) -> anyhow::Result<()> {
    let changes: serde_json::Map<String, Value> = s
        .transfers
        .lock()
        .await
        .iter()
        .filter_map(|(id, live)| live.data.get("progress").map(|v| (id.clone(), v.clone())))
        .collect();
    if !changes.is_empty() {
        sqlx::query(
            "UPDATE jobs SET progress=p.value FROM json_each(?) p
                     WHERE jobs.id=p.key AND jobs.status='active' AND jobs.progress<>p.value",
        )
        .bind(Value::Object(changes).to_string())
        .execute(&s.db)
        .await?;
    }
    Ok(())
}

pub async fn list(State(s): State<App>) -> Result<Json<Value>> {
    // '/' and its successor '0' bound a single job directory in the path index.
    let root = s
        .downloads
        .canonicalize()
        .ok()
        .map(|p| format!("{}/", p.display()));
    let rows = sqlx::query_as::<_, (String, String, i64, String, String, String, Option<String>, i64, Option<String>)>(
        "SELECT jobs.id,status,progress,name,format,quality,e.message,coalesce(r.attempt,1),
         CASE WHEN status='done' THEN (SELECT id FROM files WHERE available=1
           AND path>=?1||jobs.id||'/' AND path<?1||jobs.id||'0' ORDER BY path LIMIT 1) END FROM jobs
         LEFT JOIN job_resume r ON r.id=jobs.id
         LEFT JOIN operation_errors e ON e.task='Загрузка' AND e.item=jobs.id AND status='failed'
         ORDER BY CASE status WHEN 'active' THEN 0 WHEN 'queued' THEN 1 ELSE 2 END,
         CASE WHEN status IN ('active','queued') THEN max(created,coalesce(r.retry_at,0)) END, created DESC, jobs.rowid",
    )
    .bind(root)
    .fetch_all(&s.db)
    .await?;
    let live: std::collections::HashMap<_, _> = s
        .transfers
        .lock()
        .await
        .iter()
        .map(|(id, t)| (id.clone(), t.data.clone()))
        .collect();
    Ok(Json(Value::Array(
        rows.into_iter()
            .map(|(id, status, progress, name, format, quality, error, attempt, track)| {
                let transfer = live.get(&id).filter(|_| status == "active");
                let progress = transfer.and_then(|t|t["progress"].as_i64()).unwrap_or(progress);
                json!({ "id":id, "status":status, "progress":progress, "name":name,
                "format":format, "quality":quality, "error":error, "transfer":transfer,"attempt":attempt, "track":track })
            })
            .collect(),
    )))
}

pub async fn action(
    State(s): State<App>,
    AxPath((id, a)): AxPath<(String, String)>,
) -> Result<StatusCode> {
    match a.as_str() {
        "pause" => {
            let progress = s
                .transfers
                .lock()
                .await
                .get(&id)
                .and_then(|t| t.data["progress"].as_i64());
            let updated = sqlx::query(
                "UPDATE jobs SET status='paused',progress=coalesce(?,progress)
                WHERE id=? AND status IN ('queued','active')",
            )
            .bind(progress)
            .bind(&id)
            .execute(&s.db)
            .await?;
            if updated.rows_affected() > 0
                && let Some(live) = s.transfers.lock().await.get(&id)
            {
                live.pause.notify_one();
            }
        }
        "resume" => {
            sqlx::query(
                "UPDATE jobs SET status='queued' WHERE id=? AND status IN ('paused','failed')",
            )
            .bind(id)
            .execute(&s.db)
            .await?;
        }
        _ => return Ok(StatusCode::BAD_REQUEST),
    }
    Ok(StatusCode::NO_CONTENT)
}

const PARALLEL: usize = 20;
const NO_PEERS: Duration = Duration::from_secs(90);
const STALL: Duration = Duration::from_secs(300);

enum Outcome {
    Downloaded { remove: Vec<PathBuf> },
    Skipped,
    Stalled(&'static str),
}
struct ZTorrent {
    client: ztorrent_rust::Client,
    checks: tokio::sync::Semaphore,
    selection: Mutex<()>,
    peer: Option<std::net::SocketAddr>,
}
impl ZTorrent {
    async fn new(s: &App, peer: Option<std::net::SocketAddr>) -> anyhow::Result<Self> {
        let builder = Utp::apply(ztorrent_rust::Client::builder())
            .download_dir(&s.downloads)
            .public_trackers_only()
            .session_peer_limit(512)
            .utp(true)
            .trackers(peer.is_none());
        let builder = if peer.is_some() {
            builder.dht(false).listen(([127, 0, 0, 1], 0).into())
        } else {
            builder
        };
        Ok(Self {
            client: builder.build().await?,
            checks: tokio::sync::Semaphore::new(3),
            selection: Mutex::default(),
            peer,
        })
    }

    async fn run(
        &self,
        s: &App,
        id: &str,
        source: &str,
        format: &str,
        quality: &str,
    ) -> anyhow::Result<()> {
        let dir = s.downloads.join(id);
        anyhow::ensure!(hash(source).as_deref() == Some(id), "unexpected job hash");
        let incoming = dedupe::incoming_tier(Some(format), Some(quality));
        sqlx::query("INSERT OR IGNORE INTO job_resume(id) VALUES(?)")
            .bind(id)
            .execute(&s.db)
            .await?;
        let (attempt, remaining, cached) = sqlx::query_as::<_, (i64, i64, Option<Vec<u8>>)>(
            "SELECT attempt,deadline-unixepoch(),metainfo FROM job_resume WHERE id=?",
        )
        .bind(id)
        .fetch_one(&s.db)
        .await?;
        anyhow::ensure!(remaining > 0, "Истёк суточный лимит загрузки");
        let deadline = tokio::time::Instant::now() + Duration::from_secs(remaining as u64);
        let pause = s
            .transfers
            .lock()
            .await
            .entry(id.to_owned())
            .or_default()
            .pause
            .clone();
        let phase = |name: &'static str| async move {
            if let Some(t) = s.transfers.lock().await.get_mut(id) {
                t.data = json!({"phase":name,"attempt":attempt});
            }
        };
        let mut handle = None;
        let outcome = {
            let result = async {
                let mut peers: Vec<_> = self.peer.into_iter().collect();
                let raw = match cached
                    .and_then(|data| ztorrent_rust::Client::cached_metainfo(source, &data).ok())
                {
                    Some(raw) => raw,
                    None => {
                        phase("search").await;
                        let exchanges = AtomicUsize::new(0);
                        let lookup = self.client.resolve_metainfo_observed(
                            source,
                            self.peer.as_slice(),
                            &exchanges,
                        );
                        let lookup = tokio::time::timeout(NO_PEERS, lookup);
                        tokio::pin!(lookup);
                        let (raw, peer) = loop {
                            tokio::select! {
                                r = &mut lookup => match r {
                                    Ok(Ok(found)) => break found,
                                    Ok(Err(err)) if attempt >= 3 && err.to_string() != "no peer supplied valid metadata" => return Err(err),
                                    _ => return Ok(Outcome::Stalled("Не получены метаданные от пиров")),
                                },
                                _ = tokio::time::sleep(Duration::from_secs(1)) => {
                                    phase(if exchanges.load(Ordering::Relaxed)>0 {"metadata"} else {"search"}).await;
                                }
                            }
                        };
                        anyhow::ensure!(
                            ztorrent_rust::Client::matches_btih(&raw, id),
                            "unexpected metadata"
                        );
                        sqlx::query("UPDATE job_resume SET metainfo=? WHERE id=?")
                            .bind(&raw)
                            .bind(id)
                            .execute(&s.db)
                            .await?;
                        if let Some(addr) = peer
                            && !peers.contains(&addr)
                        {
                            peers.push(addr);
                        }
                        raw
                    }
                };
                phase("registration").await;
                let overwrite = tokio::fs::try_exists(&dir).await?;
                let t = {
                    let _slot = if overwrite {
                        let permit = self.checks.acquire().await?;
                        phase("checking").await;
                        Some(permit)
                    } else {
                        None
                    };
                    handle.insert(
                        self.client
                            .add_labeled(
                                raw.as_slice(),
                                ztorrent_rust::AddOptions {
                                    peers,
                                    paused: true,
                                    overwrite,
                                    ..Default::default()
                                },
                                vec![],
                                Some(id.to_owned()),
                            )
                            .await?,
                    )
                };
                drop(raw);
                phase("selection").await;
                let files = t.files()?;
                let root_name = t.status()?.name;
                sqlx::query("UPDATE jobs SET name=? WHERE id=? AND name<>?")
                    .bind(&root_name)
                    .bind(id)
                    .bind(&root_name)
                    .execute(&s.db)
                    .await?;
                let paths: Vec<PathBuf> = files
                    .iter()
                    .map(|file| std::path::Path::new(&root_name).join(&file.path))
                    .collect();
                anyhow::ensure!(!paths.is_empty(), "empty torrent");
                let mut selected = {
                    let _selection = self.selection.lock().await;
                    dedupe::Library::load(&s.db)
                        .await?
                        .select_files(&paths, incoming)
                };
                // A restart between scanning and marking the job done must not
                // mistake this job's own indexed files for disposable duplicates.
                if overwrite && selected.len() < paths.len() {
                    let root = dir.canonicalize()?;
                    let indexed = sqlx::query_scalar::<_, String>(
                        "SELECT path FROM files WHERE instr(path, ?)=1",
                    )
                    .bind(format!("{}/", root.display()))
                    .fetch_all(&s.db)
                    .await?;
                    let indexed: std::collections::HashSet<_> = indexed
                        .iter()
                        .map(|file| cue::source(std::path::Path::new(file)))
                        .collect();
                    selected.extend(paths.iter().enumerate().filter_map(|(i, p)| {
                        indexed.contains(root.join(p).as_path()).then_some(i)
                    }));
                    selected.sort_unstable();
                    selected.dedup();
                }
                if selected.is_empty() {
                    let st = t.status()?;
                    sqlx::query(
                        "UPDATE jobs SET name=?,progress=100,status='skipped' WHERE id=? AND status='active'",
                    )
                    .bind(st.name)
                    .bind(id)
                    .execute(&s.db)
                    .await?;
                    return Ok::<_, anyhow::Error>(Outcome::Skipped);
                }
                let selected_total: usize = selected
                    .iter()
                    .filter_map(|&index| files.get(index).map(|file| file.length))
                    .sum();
                let remove: Vec<PathBuf> = (0..paths.len())
                    .filter(|index| !selected.contains(index))
                    .map(|index| paths[index].clone())
                    .collect();
                if selected.len() != paths.len() {
                    t.select_files(selected.iter().copied()).await?;
                }
                t.resume().await?;
                let mut last_bytes = 0;
                let mut changed = tokio::time::Instant::now();
                loop {
                    let st = t.status()?;
                    if st.progress_bytes > last_bytes {
                        changed = tokio::time::Instant::now();
                        last_bytes = st.progress_bytes;
                    } else if st.peers == 0 && changed.elapsed() >= NO_PEERS {
                        return Ok(Outcome::Stalled("Нет подключённых пиров"));
                    } else if changed.elapsed() >= STALL {
                        return Ok(Outcome::Stalled("Нет прогресса загрузки"));
                    }
                    let activity = t.activity()?;
                    // Pieces crossing file boundaries can include unselected data.
                    let verified = if selected.len() == files.len() {
                        st.progress_bytes
                    } else {
                        selected.iter().map(|&i| activity.verified_bytes[i]).sum()
                    };
                    let pct = (100 * verified / selected_total.max(1)).min(100);
                    if let Some(live) = s.transfers.lock().await.get_mut(id) {
                        live.data = json!({
                            "phase": "transfer", "attempt": attempt, "progress":pct,
                            "verified": verified, "total": selected_total,
                            "down": st.download_bps, "up": st.upload_bps,
                            "peers": st.peers, "seeds": st.seeds,
                            "incoming":activity.connections.iter().filter(|c|c.incoming).count(),
                            "requests":activity.requests,
                            "idle": changed.elapsed().as_secs()
                        });
                    }
                    if let Ok(done) = tokio::time::timeout(Duration::from_secs(2), t.wait()).await {
                        done?;
                        break;
                    }
                }
                Ok::<_, anyhow::Error>(Outcome::Downloaded { remove })
            };
            tokio::select! {
                biased;
                _ = pause.notified() => Ok(None),
                _ = tokio::time::sleep_until(deadline) => Err(anyhow::anyhow!("Истёк суточный лимит загрузки")),
                r = result => r.map(Some),
            }
        };
        if let Some(t) = handle {
            t.remove().await?;
        }
        match outcome? {
            None => return Ok(()),
            Some(Outcome::Stalled(reason)) => {
                eprintln!("Transfer {id}, попытка {attempt}: {reason}");
                requeue(&s.db, id, attempt).await?;
            }
            Some(Outcome::Skipped) => {
                tokio::fs::remove_dir_all(&dir).await?;
            }
            Some(Outcome::Downloaded { remove }) => {
                phase("indexing").await;
                for path in remove {
                    let target = dir.join(&path);
                    let _ = tokio::fs::remove_file(&target).await;
                    let mut parent = target.parent().map(ToOwned::to_owned);
                    while let Some(folder) = parent {
                        if folder == dir
                            || !folder.starts_with(&dir)
                            || tokio::fs::remove_dir(&folder).await.is_err()
                        {
                            break;
                        }
                        parent = folder.parent().map(ToOwned::to_owned);
                    }
                }
                let count = catalog::scan(&s.db, &dir).await?;
                anyhow::ensure!(count > 0, "no readable tracks");
                sqlx::query(
                    "UPDATE jobs SET status='done', progress=100 WHERE id=? AND status='active'",
                )
                .bind(id)
                .execute(&s.db)
                .await?;
            }
        }
        Ok(())
    }
}

fn retry_delay(attempt: i64) -> i64 {
    (30 * 2_i64.pow((attempt.clamp(1, 7) - 1) as u32)).min(1800)
}

#[test]
fn retries_continue_after_three_attempts() {
    assert_eq!(
        [1, 2, 3, 4, 7, 100].map(retry_delay),
        [30, 60, 120, 240, 1800, 1800]
    );
}

async fn requeue(db: &SqlitePool, id: &str, attempt: i64) -> anyhow::Result<()> {
    let mut tx = db.begin().await?;
    if sqlx::query("UPDATE jobs SET status='queued' WHERE id=? AND status='active'")
        .bind(id)
        .execute(&mut *tx)
        .await?
        .rows_affected()
        > 0
    {
        sqlx::query("UPDATE job_resume SET attempt=attempt+1,retry_at=min(deadline,unixepoch()+?) WHERE id=?")
            .bind(retry_delay(attempt))
            .bind(id)
            .execute(&mut *tx)
            .await?;
    }
    tx.commit().await?;
    Ok(())
}

async fn process_queue(s: &App) -> anyhow::Result<()> {
    sqlx::query("UPDATE jobs SET status='queued' WHERE status='active'")
        .execute(&s.db)
        .await?;
    s.transfers.lock().await.clear();
    // A library with no pending transfers does not need to join the DHT.
    while !sqlx::query_scalar::<_, bool>("SELECT EXISTS(SELECT 1 FROM jobs WHERE status='queued')")
        .fetch_one(&s.db)
        .await?
    {
        tokio::time::sleep(Duration::from_secs(1)).await;
    }
    let engine = Arc::new(ZTorrent::new(s, None).await?);
    operations::report(&s.db, "Очередь", None).await;
    dispatch(s, engine).await
}

async fn dispatch(s: &App, engine: Arc<ZTorrent>) -> anyhow::Result<()> {
    let mut tasks = tokio::task::JoinSet::new();
    let mut flush = tokio::time::interval(Duration::from_secs(5));
    flush.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
    loop {
        if tasks.len() < PARALLEL {
            let jobs = sqlx::query_as::<_, (String,String,String,String)>(
                "SELECT jobs.id,source,format,quality FROM jobs LEFT JOIN job_resume r ON jobs.id=r.id
                 WHERE status='queued' AND coalesce(r.retry_at,0)<=unixepoch()
                 ORDER BY max(created,coalesce(r.retry_at,0)),jobs.rowid LIMIT ?"
            ).bind(PARALLEL as i64).fetch_all(&s.db).await?;
            for (id, source, format, quality) in jobs {
                if tasks.len() == PARALLEL {
                    break;
                }
                // A quick pause/resume may requeue a job before its old handle is removed.
                if s.transfers.lock().await.contains_key(&id) {
                    continue;
                }
                s.transfers.lock().await.insert(id.clone(), Live::default());
                if sqlx::query("UPDATE jobs SET status='active' WHERE id=? AND status='queued'")
                    .bind(&id)
                    .execute(&s.db)
                    .await?
                    .rows_affected()
                    == 0
                {
                    s.transfers.lock().await.remove(&id);
                    continue;
                }
                let engine = engine.clone();
                let s = s.clone();
                tasks.spawn(async move {
                    let result = engine.run(&s, &id, &source, &format, &quality).await;
                    (id, result)
                });
            }
        }
        tokio::select! {
            Some(joined) = tasks.join_next(), if !tasks.is_empty() => {
                let (id, result) = joined?;
                s.transfers.lock().await.remove(&id);
                if let Err(err) = result {
                    eprintln!("Transfer {id}: {err:#}");
                    if sqlx::query("UPDATE jobs SET status='failed' WHERE id=? AND status='active'")
                        .bind(&id).execute(&s.db).await?.rows_affected() > 0 {
                        operations::issue(&s.db, "Загрузка", &id, &err.to_string()).await?;
                    }
                }
            }
            _ = flush.tick() => {
                if let Err(err) = checkpoint(s).await {
                    eprintln!("Download checkpoint: {err:#}");
                }
            }
            _ = tokio::time::sleep(Duration::from_secs(1)), if tasks.len()<PARALLEL => {}
        }
    }
}

pub async fn worker(s: App) {
    while let Err(err) = process_queue(&s).await {
        operations::report(&s.db, "Очередь", Some(err)).await;
        tokio::time::sleep(Duration::from_secs(5)).await;
    }
}
#[test]
fn valid_id() {
    let h = "a".repeat(40);
    assert_eq!(hash(&format!("magnet:?xt=urn:btih:{h}&dn=test")), Some(h));
    assert!(hash("magnet:?xt=urn:btih:../abc").is_none())
}

#[tokio::test]
async fn utp_changes_wait_for_restart() -> anyhow::Result<()> {
    let dir = tempfile::tempdir()?;
    let s = test_app(dir.path(), vec![]).await?;
    assert_eq!(
        json!(Utp::load(&s.db).await?),
        json!({"fast_start":true, "hybrid":false})
    );
    for (fast_start, hybrid) in [
        (false, false),
        (true, false),
        (false, true),
        (true, true),
        (false, false),
    ] {
        let input = Utp { fast_start, hybrid };
        let Json(reply) = configure(State(s.clone()), Json(input))
            .await
            .map_err(|e| e.0)?;
        assert_eq!(reply["settings"], json!(input));
        assert_eq!(reply["restart"], !fast_start || hybrid);
    }
    Ok(())
}

#[tokio::test]
async fn attach_original_trackers() -> anyhow::Result<()> {
    let dir = tempfile::tempdir()?;
    let s = test_app(dir.path(), vec![]).await?;
    let id = "b".repeat(40);
    let uri = format!("magnet:?xt=urn:btih:{id}");
    sqlx::query("INSERT INTO jobs(id,source,status,progress) VALUES(?,?,'paused',37)")
        .bind(&id)
        .bind(&uri)
        .execute(&s.db)
        .await?;
    let magnet = format!(
        "{uri}&tr=https%3A%2F%2Ftracker.example%2Fa%3Fx%3D1%26y%3D2&tr=udp://tracker.example:8080/a&tr=http://127.1/&tr=http://[::1]/&tr=udp://10.1.1.1:80&tr=http://user:pass@tracker.example&ws=http://example.org"
    );
    let _ = add(
        State(s.clone()),
        Json(Submission {
            magnet,
            authorized: true,
            format: None,
            quality: None,
        }),
    )
    .await
    .map_err(|e| e.0)?;
    let row = sqlx::query_as::<_, (String, String, i64)>("SELECT source,status,progress FROM jobs")
        .fetch_one(&s.db)
        .await?;
    assert_eq!(
        row,
        (
            format!(
                "{uri}&tr=https%3A%2F%2Ftracker.example%2Fa%3Fx%3D1%26y%3D2&tr=udp%3A%2F%2Ftracker.example%3A8080%2Fa"
            ),
            "paused".into(),
            37
        )
    );
    Ok(())
}

#[cfg(test)]
pub(crate) async fn test_app(root: &std::path::Path, music: Vec<PathBuf>) -> anyhow::Result<App> {
    let db = SqlitePool::connect("sqlite::memory:").await?;
    catalog::init(&db).await?;
    Ok(Arc::new(Server {
        db,
        data: root.join("data"),
        downloads: root.join("work/downloads"),
        work: root.join("work"),
        music,
        password: String::new(),
        session: String::new(),
        transfers: Default::default(),
        recommendations: Default::default(),
        scan: Mutex::default(),
        convert: Mutex::default(),
        providers: providers::Providers::new()?,
        mesh: mesh::Service::default(),
    }))
}

#[tokio::test]
async fn download_art_uses_only_imported_tracks() -> anyhow::Result<()> {
    let root = tempfile::tempdir()?;
    let s = test_app(root.path(), vec![]).await?;
    std::fs::create_dir_all(&s.downloads)?;
    let downloads = s.downloads.canonicalize()?;
    for (id, status) in [("a", "active"), ("b", "done"), ("bc", "done")] {
        sqlx::query("INSERT INTO jobs(id,source,status) VALUES(?,?,?)")
            .bind(id)
            .bind(id)
            .bind(status)
            .execute(&s.db)
            .await?;
        sqlx::query("INSERT INTO files(id,path,stamp,tags,available) VALUES(?,?,'1','{}',?)")
            .bind(id)
            .bind(downloads.join(id).join("song.flac").to_string_lossy())
            .bind(id != "b")
            .execute(&s.db)
            .await?;
    }
    let Json(rows) = list(State(s)).await.map_err(|e| e.0)?;
    let rows = rows.as_array().unwrap();
    assert_eq!(rows.len(), 3);
    for row in rows {
        assert_eq!(
            row["track"],
            if row["id"] == "bc" {
                json!("bc")
            } else {
                Value::Null
            }
        );
    }
    Ok(())
}

#[tokio::test]
async fn checkpoint_preserves_pause_and_live_progress() -> anyhow::Result<()> {
    let root = tempfile::tempdir()?;
    let s = test_app(root.path(), vec![]).await?;
    for (id, pct) in [("a", 41), ("b", 53)] {
        sqlx::query("INSERT INTO jobs(id,source,status) VALUES(?,?,'active')")
            .bind(id)
            .bind(id)
            .execute(&s.db)
            .await?;
        s.transfers.lock().await.insert(
            id.into(),
            Live {
                data: json!({"progress":pct}),
                ..Default::default()
            },
        );
    }
    let Json(rows) = list(State(s.clone())).await.map_err(|e| e.0)?;
    assert_eq!(rows[0]["progress"], 41);
    checkpoint(&s).await?;
    let pause = s.transfers.lock().await["a"].pause.clone();
    s.transfers.lock().await.get_mut("a").unwrap().data["progress"] = json!(46);
    action(State(s.clone()), AxPath(("a".into(), "pause".into())))
        .await
        .map_err(|e| e.0)?;
    tokio::time::timeout(Duration::from_secs(1), pause.notified()).await?;
    s.transfers.lock().await.get_mut("a").unwrap().data["progress"] = json!(48);
    checkpoint(&s).await?;
    assert_eq!(
        sqlx::query_scalar::<_, i64>("SELECT progress FROM jobs ORDER BY id")
            .fetch_all(&s.db)
            .await?,
        [46, 53]
    );
    Ok(())
}

#[tokio::test]
async fn parallel_queue_releases_paused_slot() -> anyhow::Result<()> {
    let root = tempfile::tempdir()?;
    let s = test_app(root.path(), vec![]).await?;
    // Accept no handshakes so every metadata lookup remains pending.
    let peer = tokio::net::TcpListener::bind("127.0.0.1:0").await?;
    let engine = Arc::new(ZTorrent::new(&s, Some(peer.local_addr()?)).await?);
    for i in 1..=PARALLEL + 1 {
        let id = format!("{i:040x}");
        sqlx::query("INSERT INTO jobs(id,source,status) VALUES(?,?,'queued')")
            .bind(&id)
            .bind(format!("magnet:?xt=urn:btih:{id}"))
            .execute(&s.db)
            .await?;
    }
    let delayed = format!("{:040x}", 1);
    sqlx::query("UPDATE jobs SET status='active' WHERE id=?")
        .bind(&delayed)
        .execute(&s.db)
        .await?;
    sqlx::query("INSERT INTO job_resume(id,attempt,deadline) VALUES(?,3,unixepoch()+60)")
        .bind(&delayed)
        .execute(&s.db)
        .await?;
    requeue(&s.db, &delayed, 3).await?;
    assert!(
        sqlx::query_scalar::<_, bool>("SELECT retry_at=deadline FROM job_resume WHERE id=?")
            .bind(&delayed)
            .fetch_one(&s.db)
            .await?
    );
    let check = async {
        for paused in [false, true] {
            let mut expected = vec!["active"; PARALLEL];
            if paused {
                expected.push("paused");
            } else {
                expected.insert(0, "queued");
            }
            loop {
                let statuses =
                    sqlx::query_scalar::<_, String>("SELECT status FROM jobs ORDER BY rowid")
                        .fetch_all(&s.db)
                        .await?;
                if statuses == expected {
                    break;
                }
                tokio::time::sleep(Duration::from_millis(20)).await;
            }
            let Json(snapshot) = list(State(s.clone())).await.map_err(|e| e.0)?;
            assert_eq!(snapshot[0]["status"], "active");
            assert_eq!(snapshot[PARALLEL]["transfer"], Value::Null);
            if !paused {
                assert_eq!(snapshot[PARALLEL]["attempt"], 4);
                for command in ["pause", "resume"] {
                    action(State(s.clone()), AxPath((delayed.clone(), command.into())))
                        .await
                        .map_err(|e| e.0)?;
                }
                let last = format!("{:040x}", PARALLEL + 1);
                action(State(s.clone()), AxPath((last, "pause".into())))
                    .await
                    .map_err(|e| e.0)?;
            }
        }
        Ok(())
    };
    tokio::select! {
        result = dispatch(&s, engine) => result,
        result = tokio::time::timeout(Duration::from_secs(5), check) => result?,
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn loopback_import() -> anyhow::Result<()> {
    let root = std::env::temp_dir()
        .canonicalize()?
        .join(format!("sideb-test-{}", uuid::Uuid::new_v4()));
    let music = root.join("music");
    std::fs::create_dir_all(&music)?;
    let source = ztorrent_rust::Client::builder()
        .download_dir(&music)
        .listen(([127, 0, 0, 1], 0).into())
        .dht(false)
        .trackers(false)
        .build()
        .await?;
    let file = music.join("tone.flac");
    let ok = std::process::Command::new("ffmpeg")
        .args([
            "-loglevel",
            "error",
            "-f",
            "lavfi",
            "-i",
            "sine=frequency=770:sample_rate=48000",
            "-t",
            "2",
        ])
        .arg(&file)
        .status()?;
    assert!(ok.success());
    let seed = source.seed("tone.flac").await?;
    let magnet = seed.magnet()?;
    let id = hash(&magnet).unwrap();
    let s = test_app(&root, vec![music]).await?;
    sqlx::query(
        "INSERT INTO jobs(id,source,status,format,quality) VALUES(?,?,'active','MP3','128 kbps')",
    )
    .bind(&id)
    .bind(&magnet)
    .execute(&s.db)
    .await?;
    assert!(
        !albums::publication_roots(&s)
            .await?
            .contains(&s.downloads.join(&id))
    );
    let engine = ZTorrent::new(&s, Some(source.local_addr())).await?;
    // Interrupt registration, then resume with no reachable metadata source.
    std::fs::create_dir_all(s.downloads.join(&id))?;
    let gate = engine.checks.acquire_many(3).await?;
    let uri = format!("magnet:?xt=urn:btih:{id}");
    tokio::select! {
        result = engine.run(&s,&id,&uri,"MP3","128 kbps") => panic!("early exit: {result:?}"),
        result = tokio::time::timeout(Duration::from_secs(10), async {
            while !s.transfers.lock().await.get(&id).is_some_and(|t| t.data["phase"]=="registration") {
                tokio::time::sleep(Duration::from_millis(20)).await;
            }
        }) => result?,
    }
    drop(gate);
    engine.client.close().await;
    let addr = source.local_addr();
    source.close().await;
    requeue(&s.db, &id, 1).await?;
    let (attempt, delayed, raw) = sqlx::query_as::<_, (i64, bool, Vec<u8>)>(
        "SELECT attempt,retry_at>unixepoch(),metainfo FROM job_resume",
    )
    .fetch_one(&s.db)
    .await?;
    assert_eq!((attempt, delayed), (2, true));
    let with_tracker = ztorrent_rust::Client::cached_metainfo(
        &format!("{uri}&tr=https://tracker.example/path"),
        &raw,
    )?;
    assert!(with_tracker.windows(15).any(|w| w == b"tracker.example"));
    assert_eq!(
        ztorrent_rust::Client::cached_metainfo(&uri, &with_tracker)?,
        raw
    );
    assert!(ztorrent_rust::Client::matches_btih(&raw, &id));
    assert!(!ztorrent_rust::Client::matches_btih(&raw, &"0".repeat(40)));
    sqlx::query("UPDATE jobs SET status='active'")
        .execute(&s.db)
        .await?;
    std::fs::create_dir_all(s.downloads.join(&id))?;
    std::fs::copy(&file, s.downloads.join(&id).join("tone.flac"))?;
    let engine = ZTorrent::new(&s, Some(addr)).await?;
    tokio::time::timeout(
        Duration::from_secs(15),
        engine.run(
            &s,
            &id,
            &format!("magnet:?xt=urn:btih:{id}"),
            "MP3",
            "128 kbps",
        ),
    )
    .await??;
    assert_eq!(
        sqlx::query_scalar::<_, String>("SELECT status FROM jobs")
            .fetch_one(&s.db)
            .await?,
        "done"
    );
    assert!(
        albums::publication_roots(&s)
            .await?
            .contains(&s.downloads.join(&id))
    );
    catalog::scan(&s.db, &s.downloads.join(&id)).await?;
    let paths = sqlx::query_scalar::<_, String>("SELECT path FROM files")
        .fetch_all(&s.db)
        .await?;
    assert_eq!(paths.len(), 1);
    albums::check_import_pin(&s).await?;
    assert_eq!(std::fs::read(&paths[0])?, std::fs::read(file)?);
    sqlx::query("UPDATE files SET stamp='legacy', tags='{}'")
        .execute(&s.db)
        .await?;
    sqlx::query(
        "INSERT INTO revisions(file_id,provider,fields) SELECT id,'manual','{}' FROM files",
    )
    .execute(&s.db)
    .await?;
    assert_eq!(catalog::refresh_imports(&s.db, &s.downloads).await?, 1);
    assert_eq!(catalog::refresh_imports(&s.db, &s.downloads).await?, 0);
    assert_eq!(sqlx::query_scalar::<_,i64>("SELECT count(*) FROM files JOIN revisions ON file_id=files.id WHERE json_type(tags,'$.genre')='text' AND provider='manual'").fetch_one(&s.db).await?,1);
    assert_eq!(
        sqlx::query_scalar::<_, i64>("SELECT count(*) FROM job_resume")
            .fetch_one(&s.db)
            .await?,
        0
    );

    std::fs::remove_dir_all(root)?;
    Ok(())
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn loopback_skip_owned() -> anyhow::Result<()> {
    let root = std::env::temp_dir()
        .canonicalize()?
        .join(format!("sideb-skip-{}", uuid::Uuid::new_v4()));
    let seed_root = root.join("seed");
    let album = seed_root.join("Artist - Album");
    std::fs::create_dir_all(&album)?;
    let file = album.join("01 - Song.flac");
    let ok = std::process::Command::new("ffmpeg")
        .args([
            "-loglevel",
            "error",
            "-f",
            "lavfi",
            "-i",
            "anullsrc",
            "-t",
            "2",
        ])
        .arg(&file)
        .status()?;
    assert!(ok.success());
    let source = ztorrent_rust::Client::builder()
        .download_dir(&seed_root)
        .listen(([127, 0, 0, 1], 0).into())
        .dht(false)
        .trackers(false)
        .build()
        .await?;
    let seed = source.seed("Artist - Album").await?;
    let magnet = seed.magnet()?;
    let id = hash(&magnet).unwrap();
    let s = test_app(&root, vec![]).await?;
    let tags = json!({
        "title": "Song", "artist": "Artist", "albumArtist": "Artist",
        "album": "Album", "format": "flac", "bitrate": 900000, "duration": 2
    });
    sqlx::query("INSERT INTO files(id,path,stamp,tags,available) VALUES('owned',?,'v1',?,1)")
        .bind(root.join("owned.flac").to_string_lossy())
        .bind(tags.to_string())
        .execute(&s.db)
        .await?;
    sqlx::query(
        "INSERT INTO jobs(id,source,status,format,quality) VALUES(?,?,'active','FLAC','Lossless')",
    )
    .bind(&id)
    .bind(&magnet)
    .execute(&s.db)
    .await?;
    let engine = ZTorrent::new(&s, Some(source.local_addr())).await?;
    // A fresh job needs no disk verification slot.
    let _busy = engine.checks.acquire_many(3).await?;
    tokio::time::timeout(
        Duration::from_secs(15),
        engine.run(
            &s,
            &id,
            &format!("magnet:?xt=urn:btih:{id}"),
            "FLAC",
            "Lossless",
        ),
    )
    .await??;
    assert_eq!(
        sqlx::query_scalar::<_, String>("SELECT status FROM jobs")
            .fetch_one(&s.db)
            .await?,
        "skipped"
    );
    assert!(!s.downloads.join(&id).exists());
    source.close().await;
    std::fs::remove_dir_all(root)?;
    Ok(())
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn loopback_downloads_only_missing_track() -> anyhow::Result<()> {
    let root = std::env::temp_dir()
        .canonicalize()?
        .join(format!("sideb-part-{}", uuid::Uuid::new_v4()));
    let seed_root = root.join("seed");
    let album = seed_root.join("Artist - Album");
    std::fs::create_dir_all(&album)?;
    for name in ["01 - Owned.flac", "02 - New.flac"] {
        let ok = std::process::Command::new("ffmpeg")
            .args([
                "-loglevel",
                "error",
                "-f",
                "lavfi",
                "-i",
                "anullsrc",
                "-t",
                "2",
            ])
            .arg(album.join(name))
            .status()?;
        assert!(ok.success());
    }
    let source = ztorrent_rust::Client::builder()
        .download_dir(&seed_root)
        .listen(([127, 0, 0, 1], 0).into())
        .dht(false)
        .trackers(false)
        .build()
        .await?;
    let seed = source.seed("Artist - Album").await?;
    let magnet = seed.magnet()?;
    let id = hash(&magnet).unwrap();
    let s = test_app(&root, vec![]).await?;
    let tags = json!({
        "title": "Owned", "artist": "Artist", "albumArtist": "Artist",
        "album": "Album", "format": "flac", "bitrate": 900000, "duration": 2
    });
    sqlx::query("INSERT INTO files(id,path,stamp,tags,available) VALUES('owned',?,'v1',?,1)")
        .bind(root.join("owned.flac").to_string_lossy())
        .bind(tags.to_string())
        .execute(&s.db)
        .await?;
    sqlx::query("INSERT INTO jobs(id,source,status,format,quality) VALUES(?,?,'active','','')")
        .bind(&id)
        .bind(&magnet)
        .execute(&s.db)
        .await?;
    let engine = ZTorrent::new(&s, Some(source.local_addr())).await?;
    tokio::time::timeout(
        Duration::from_secs(15),
        engine.run(&s, &id, &format!("magnet:?xt=urn:btih:{id}"), "", ""),
    )
    .await??;
    assert_eq!(
        sqlx::query_scalar::<_, String>("SELECT status FROM jobs")
            .fetch_one(&s.db)
            .await?,
        "done"
    );
    let downloaded: Vec<String> = walkdir::WalkDir::new(s.downloads.join(&id))
        .into_iter()
        .filter_map(|entry| entry.ok())
        .filter(|entry| entry.file_type().is_file())
        .map(|entry| entry.file_name().to_string_lossy().into_owned())
        .collect();
    assert_eq!(downloaded, vec!["02 - New.flac"]);
    sqlx::query("UPDATE jobs SET status='active'")
        .execute(&s.db)
        .await?;
    sqlx::query("UPDATE files SET tags=json_set(?, '$.title','New') WHERE id<>'owned'")
        .bind(tags.to_string())
        .execute(&s.db)
        .await?;
    tokio::time::timeout(
        Duration::from_secs(15),
        engine.run(&s, &id, &magnet, "", ""),
    )
    .await??;
    assert!(
        s.downloads
            .join(&id)
            .join("Artist - Album/02 - New.flac")
            .is_file()
    );
    source.close().await;
    std::fs::remove_dir_all(root)?;
    Ok(())
}
