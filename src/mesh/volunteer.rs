//! Public storage is independent of publication. The worker gets only the
//! public author ID file, its own directory, quota and a liveness pipe.
use super::{App, Json, Response, StatusCode, available, binary, command, json};
use axum::{Extension, response::IntoResponse};
use serde::Deserialize;
use std::{
    path::Path,
    process::Stdio,
    time::{Duration, Instant},
};
use tokio::{
    io::{AsyncBufReadExt, BufReader, Lines},
    process::{Child, ChildStdout},
    sync::{mpsc, oneshot},
    time::timeout,
};

const STALE: Duration = Duration::from_secs(32);
const RETRY: Duration = Duration::from_secs(30);

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Change {
    enabled: bool,
    quota_mib: u32,
    revision: i64,
    #[serde(default)]
    consent: bool,
}

#[derive(Deserialize, Default)]
struct Report {
    #[serde(default)]
    bridges: Vec<String>,
    #[serde(default)]
    editions: u64,
    peers: usize,
    cards: u64,
    bytes: u64,
    served: u64,
}
struct Process {
    child: Child,
    output: Lines<BufReader<ChildStdout>>,
    started: Instant,
    deadline: tokio::time::Instant,
    report: Report,
}

impl Process {
    fn launch(root: &Path, quota: u32) -> std::io::Result<Self> {
        let mut child = command(&binary())
            .env(
                "SIFTMESH_LOCAL_AUTHOR_FILE",
                root.with_file_name("community-author.id"),
            )
            .env(
                "SIFTMESH_CONTACTS",
                root.with_file_name("community-contacts.db"),
            )
            .args(["community-volunteer", "--supervised"])
            .arg(root)
            .arg(quota.to_string())
            .args(super::community::initial_peers())
            .stdin(Stdio::piped())
            .spawn()?;
        let output = BufReader::new(child.stdout.take().expect("piped stdout")).lines();
        Ok(Self {
            child,
            output,
            started: Instant::now(),
            deadline: tokio::time::Instant::now() + STALE,
            report: Report::default(),
        })
    }

    async fn read(&mut self) -> bool {
        let Ok(Ok(Some(line))) =
            tokio::time::timeout_at(self.deadline, self.output.next_line()).await
        else {
            return false;
        };
        let Ok(r) = serde_json::from_str::<Report>(&line) else {
            return false;
        };
        self.deadline = tokio::time::Instant::now() + STALE;
        self.report = r;
        true
    }
}

struct Owner {
    enabled: bool,
    quota: u32,
    revision: i64,
    worker: Option<Process>,
    retry: Instant,
    error: Option<&'static str>,
}

impl Owner {
    async fn status(&self, app: &App) -> Response {
        let source=sqlx::query_as::<_,(String,String)>("SELECT mode,report FROM mesh_sharing WHERE id=1")
            .fetch_one(&app.db).await.ok().and_then(|(mode,raw)| {
                let v:serde_json::Value=serde_json::from_str(&raw).ok()?;
                Some(json!({"mode":mode,"originals":v["originals"],"indexed":v["indexed"],"bytes":v["bytes"],"withdrawing":v["withdrawing"]}))
            });
        let empty = Report::default();
        let stats = self.worker.as_ref().map_or(&empty, |p| &p.report);
        let mut error = self.error;
        if let Some(p) = &self.worker
            && stats.peers == 0
            && stats.bridges.is_empty()
            && p.started.elapsed() > Duration::from_secs(15)
        {
            error = Some("Нет связи с узлами. Повторяем подключение.");
        }
        Json(
            json!({"source":source,"enabled":self.enabled,"quota_mib":self.quota,"revision":self.revision,
            "available":available(&binary()),"running":self.worker.is_some(),"peers":stats.peers,
            "bridges":stats.bridges,"editions":stats.editions,
            "cards":stats.cards,"bytes":stats.bytes,"served":stats.served,"error":error}),
        )
        .into_response()
    }

    async fn stop(&mut self) {
        if let Some(mut p) = self.worker.take() {
            drop(p.child.stdin.take());
            if timeout(Duration::from_secs(2), p.child.wait())
                .await
                .is_err()
            {
                let _ = p.child.kill().await;
            }
        }
    }

    async fn change(&mut self, app: &App, root: &Path, change: Change) -> Response {
        if change.revision != self.revision {
            return (
                StatusCode::CONFLICT,
                "Настройка уже изменена. Обновите страницу.",
            )
                .into_response();
        }
        if !(1..=1048576).contains(&change.quota_mib) || (change.enabled && !change.consent) {
            return (
                StatusCode::BAD_REQUEST,
                "Подтвердите участие и выберите лимит от 1 МиБ до 1 ТиБ.",
            )
                .into_response();
        }
        if change.enabled {
            let check = command(&binary())
                .args(["community-volunteer", "--check"])
                .output();
            let checked = timeout(Duration::from_secs(4), check).await;
            if !matches!(checked, Ok(Ok(out)) if out.status.success() && out.stdout == b"community-volunteer-v2\n")
            {
                return (
                    StatusCode::SERVICE_UNAVAILABLE,
                    "Установите siftmesh-node с поддержкой сетевого хранилища.",
                )
                    .into_response();
            }
        }
        // Persist opt-out before stopping so a concurrent server shutdown cannot undo it.
        let saved = sqlx::query(
            "UPDATE mesh_volunteer SET enabled=?,quota_mib=?,revision=revision+1 WHERE id=1 AND revision=?",
        )
        .bind(change.enabled)
        .bind(change.quota_mib)
        .bind(self.revision)
        .execute(&app.db)
        .await;
        if !matches!(saved,Ok(ref r) if r.rows_affected()==1) {
            return (
                StatusCode::INTERNAL_SERVER_ERROR,
                "Не удалось сохранить настройки участия.",
            )
                .into_response();
        }
        self.stop().await;
        self.revision += 1;
        self.enabled = change.enabled;
        self.quota = change.quota_mib;
        self.error = None;
        self.retry = Instant::now();
        if self.enabled {
            self.start(root);
        } else if clear_cache(root).is_err() {
            self.error = Some("Участие отключено. Не удалось очистить кеш карточек.");
        }
        self.status(app).await
    }

    fn start(&mut self, root: &Path) {
        match Process::launch(root, self.quota) {
            Ok(p) => {
                self.worker = Some(p);
                self.error = None;
            }
            Err(_) => self.failed(),
        }
    }
    fn failed(&mut self) {
        self.error = Some("Хранитель остановлен. Повторим запуск через 30 секунд.");
        self.retry = Instant::now() + RETRY;
    }
}

fn clear_cache(root: &Path) -> std::io::Result<()> {
    if !root.try_exists()? {
        return Ok(());
    }
    if !root.symlink_metadata()?.is_dir() {
        return Err(std::io::ErrorKind::InvalidInput.into());
    }
    let lock = std::fs::OpenOptions::new()
        .write(true)
        .open(root.join("volunteer.lock"))?;
    lock.try_lock().map_err(std::io::Error::from)?;
    for name in [
        "community-parts.json",
        ".community-parts.json.pending",
        "replicas.db",
        "replicas.db-journal",
        "replicas.db-wal",
        "replicas.db-shm",
    ] {
        match std::fs::remove_file(root.join(name)) {
            Ok(()) => {}
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            Err(e) => return Err(e),
        }
    }
    Ok(())
}

type Message = (Option<Change>, oneshot::Sender<Response>);
#[derive(Clone)]
pub struct Control(mpsc::Sender<Message>);
impl Control {
    async fn call(&self, change: Option<Change>) -> Response {
        let (tx, rx) = oneshot::channel();
        if self.0.try_send((change, tx)).is_ok()
            && let Ok(reply) = rx.await
        {
            return reply;
        }
        (
            StatusCode::SERVICE_UNAVAILABLE,
            "Настройки участия временно недоступны.",
        )
            .into_response()
    }
}
pub async fn read(Extension(control): Extension<Control>) -> Response {
    control.call(None).await
}
pub async fn write(Extension(control): Extension<Control>, Json(change): Json<Change>) -> Response {
    control.call(Some(change)).await
}

pub async fn init(app: App) -> anyhow::Result<Control> {
    let (enabled, quota, revision) = sqlx::query_as::<_, (bool, u32, i64)>(
        "SELECT enabled,quota_mib,revision FROM mesh_volunteer WHERE id=1",
    )
    .fetch_one(&app.db)
    .await?;
    let root = app.data.join("siftmesh-community");
    // Upgrades may already have active publications before the next sync.
    let identity = app.data.join("community-author.id");
    if !identity.try_exists()? {
        let author = sqlx::query_scalar::<_, Option<String>>(
            "SELECT json_extract(report,'$.author') FROM mesh_sharing WHERE id=1",
        )
        .fetch_one(&app.db)
        .await?;
        if let Some(author) = author {
            std::fs::write(identity, author)?;
        }
    }
    let (tx, mut rx) = mpsc::channel::<Message>(8);
    tokio::spawn(async move {
        let mut owner = Owner {
            enabled,
            quota,
            revision,
            worker: None,
            retry: Instant::now(),
            error: None,
        };
        if !enabled && revision > 0 && clear_cache(&root).is_err() {
            owner.error = Some("Участие отключено. Не удалось очистить кеш карточек.");
        }
        loop {
            if owner.enabled && owner.worker.is_none() && owner.retry <= Instant::now() {
                owner.start(&root);
            }
            let next = async {
                match &mut owner.worker {
                    Some(p) => p.read().await,
                    None if owner.enabled => {
                        tokio::time::sleep_until(owner.retry.into()).await;
                        true
                    }
                    None => std::future::pending().await,
                }
            };
            tokio::select! {
                request = rx.recv() => {
                    let Some((change,reply)) = request else {
                        owner.stop().await;
                        return;
                    };
                    let response = match change {
                        Some(value) => owner.change(&app, &root, value).await,
                        None => owner.status(&app).await,
                    };
                    let _ = reply.send(response);
                }
                healthy = next => if !healthy {
                    owner.stop().await;
                    owner.failed();
                }
            }
        }
    });
    Ok(Control(tx))
}
