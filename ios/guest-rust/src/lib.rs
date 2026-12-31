use anyhow::{Context, Result, bail, ensure};
use serde::Deserialize;
use serde_json::{Value, json};
use std::{
    collections::{HashMap, VecDeque},
    ffi::{CStr, CString, c_char},
    net::SocketAddr,
    os::fd::AsRawFd,
    os::unix::fs::FileExt,
    path::PathBuf,
    sync::{Arc, LazyLock, Weak},
    time::Duration,
};
use tokio::{
    sync::{Mutex, Notify, OnceCell, Semaphore, mpsc, watch},
    time::timeout,
};
use ztorrent_rust::{AddOptions, Client, Torrent, Version};

// FFI calls arrive on independent Swift threads. Workers keep DHT alive between calls.
static RUNTIME: LazyLock<std::io::Result<tokio::runtime::Runtime>> = LazyLock::new(|| {
    tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .enable_all()
        .build()
});
static SESSION: LazyLock<watch::Sender<Arc<OnceCell<Engine>>>> =
    LazyLock::new(|| watch::channel(Arc::new(OnceCell::new())).0);
const MAGNET: &str = "magnet:?xt=urn:btmh:1220";

type Preview = extern "C" fn(usize, *const c_char);
static READER: LazyLock<std::sync::Mutex<Arc<Mutex<Option<mesh_client::SearchReader>>>>> =
    LazyLock::new(Default::default);

type Progress = extern "C" fn(usize, i32, usize, usize, usize, usize, u32, i32);

// The Swift feed stays alive for the blocking FFI call. Its address is only a lookup key.
static REQUESTS: LazyLock<std::sync::Mutex<HashMap<usize, mpsc::Sender<usize>>>> =
    LazyLock::new(Default::default);

// Swift registers before dispatching the blocking call, so a skip cannot race startup.
static WATCHES: LazyLock<std::sync::Mutex<HashMap<usize, watch::Sender<()>>>> =
    LazyLock::new(Default::default);

#[unsafe(no_mangle)]
pub extern "C" fn sideb_guest_watch(context: usize) {
    WATCHES
        .lock()
        .unwrap()
        .insert(context, watch::channel(()).0);
}

#[unsafe(no_mangle)]
pub extern "C" fn sideb_guest_stop(context: usize) {
    WATCHES.lock().unwrap().remove(&context);
}

struct Feed(usize);
impl Drop for Feed {
    fn drop(&mut self) {
        REQUESTS.lock().unwrap().remove(&self.0);
    }
}

#[unsafe(no_mangle)]
pub extern "C" fn sideb_guest_request(context: usize, offset: usize) {
    if let Ok(requests) = REQUESTS.lock()
        && let Some(sender) = requests.get(&context)
    {
        let _ = sender.try_send(offset);
    }
}

#[derive(Deserialize, PartialEq)]
struct Mirror {
    metainfo: String,
    url: String,
    public: bool,
}

#[derive(Deserialize)]
struct Download {
    mirror: Option<Mirror>,
    #[serde(skip)]
    progress: Option<(Progress, usize)>,
    #[serde(default)]
    playing: bool,
    path: PathBuf,
    variant: Variant,
    #[serde(default)]
    smaller: Vec<Variant>,
    #[serde(flatten)]
    kind: Kind,
}
#[derive(Deserialize)]
#[serde(tag = "op", rename_all = "lowercase")]
enum Kind {
    Download,
    Warm,
    Artwork { thumbnail: bool },
}
#[derive(Deserialize)]
struct Variant {
    hash: String,
    index: usize,
    format: String,
    #[serde(default)]
    rate: u32,
    bytes: usize,
}

#[path = "../../../src/albums/discovery.rs"]
mod discovery;
mod metadata;
#[path = "../../../src/albums/picture.rs"]
mod picture;
#[path = "../../../src/albums/reader.rs"]
mod reader;

#[derive(Default)]
struct Album {
    selection: Mutex<()>,
    playback: Notify,
}

struct Engine {
    public: bool,
    client: Client,
    _dir: tempfile::TempDir,
    foreground: Semaphore,
    background: Semaphore,
    locks: Mutex<HashMap<String, Weak<Album>>>,
    idle: Mutex<VecDeque<(String, Torrent, Option<Mirror>)>>,
    metadata: metadata::Cache,
}

impl Engine {
    async fn new(public: bool, fast_start: bool) -> Result<Self> {
        let dir = tempfile::tempdir()?;
        let client = discovery::configure(
            Client::builder()
                .download_dir(dir.path())
                .listen((if public { [0; 4] } else { [127, 0, 0, 1] }, 0).into()),
            public,
        )
        .utp_fast_start(public && fast_start)
        .web_seeds(true)
        .download_only()
        .low_latency()
        .peer_limit(12)
        .ram_bytes(160 << 20)
        .build()
        .await?;

        Ok(Self {
            public,
            client,
            _dir: dir,
            foreground: Semaphore::new(1),
            background: Semaphore::new(1),
            locks: Mutex::default(),
            idle: Mutex::default(),
            metadata: metadata::Cache::default(),
        })
    }

    async fn download(&self, mut request: Download, peers: Vec<SocketAddr>) -> Result<Value> {
        let v = &request.variant;
        let path = &request.path;
        let (extension, limit) = match request.kind {
            Kind::Download | Kind::Warm => ("opus", v.bytes),
            Kind::Artwork { thumbnail } => ("art", if thumbnail { 512 << 10 } else { 4 << 20 }),
        };
        ensure!(
            v.hash.len() == 64
                && v.hash.bytes().all(|c| c.is_ascii_hexdigit())
                && v.index < 256
                && v.format == "opus"
                && (47..=48 << 20).contains(&v.bytes),
            "Некорректный вариант Opus"
        );
        ensure!(
            path.is_absolute() && path.extension().is_some_and(|ext| ext == extension),
            "Некорректный путь"
        );

        // select_files replaces the selection for the entire torrent.
        let key = v.hash.to_ascii_lowercase();
        let trace = std::env::var("SIDEB_PROBE").as_deref() == Ok("playback");
        let label = v.hash[..8].to_owned();
        let audio = matches!(request.kind, Kind::Download);
        let warm = matches!(request.kind, Kind::Warm);
        let mut stop = request
            .progress
            .map(|(_, id)| {
                WATCHES
                    .lock()
                    .unwrap()
                    .get(&id)
                    .map(watch::Sender::subscribe)
                    .context("Отменено")
            })
            .transpose()?;
        if trace {
            eprintln!("ZT transfer {label} audio={audio} queued index={}", v.index);
        }
        let lock = {
            let mut locks = self.locks.lock().await;
            locks.retain(|_, entry| entry.strong_count() > 0);
            let slot = locks.entry(key.clone()).or_default();
            slot.upgrade().unwrap_or_else(|| {
                let lock = Arc::new(Album::default());
                *slot = Arc::downgrade(&lock);
                lock
            })
        };
        let playback = lock.playback.notified();
        if audio {
            lock.playback.notify_waiters();
        }
        let interrupt = async {
            tokio::select! {
                _ = playback, if !audio => (),
                _ = tokio::time::sleep(Duration::from_secs(3)), if warm => (),
                _ = async { if let Some(rx) = &mut stop { let _ = rx.changed().await; } }, if stop.is_some() => (),
                else => std::future::pending().await,
            }
        };
        tokio::pin!(interrupt);
        // A manual save must not occupy the player's slot.
        let _slot = if audio || warm {
            let slot = if request.playing {
                &self.foreground
            } else {
                &self.background
            };
            Some(tokio::select! {
                biased;
                _ = &mut interrupt => bail!("Отменено"),
                permit = slot.acquire() => permit?,
            })
        } else {
            None
        };
        let _album = tokio::select! {
            biased;
            _ = &mut interrupt => bail!("Отменено"),
            guard = lock.selection.lock() => guard,
        };
        if trace {
            eprintln!("ZT transfer {label} audio={audio} acquired");
        }
        let cached = {
            let mut idle = self.idle.lock().await;
            idle.iter()
                .position(|(hash, ..)| *hash == key)
                .and_then(|i| idle.remove(i))
        };
        let mirror = request.mirror.take();
        let mirrored = mirror.is_some();
        let cached = match cached {
            Some((_, torrent, previous)) if previous == mirror => Some(torrent),
            Some((_, old, _)) => {
                old.remove().await?;
                None
            }
            None => None,
        };
        let torrent = if let Some(torrent) = cached {
            torrent
        } else if let Some(mirror) = &mirror {
            self.open_mirror(&key, v.index, mirror).await?
        } else {
            timeout(
                Duration::from_secs(18),
                self.open_album(&key, v.index, peers, &mut interrupt),
            )
            .await
            .context("Не удалось получить метаданные раздачи")??
        };
        if trace {
            eprintln!("ZT transfer {label} audio={audio} registered");
        }
        let transfer_job = async {
            let initial = torrent.status()?;
            let mut last = initial.received_bytes;
            let mut verified = initial.progress_bytes;
            let mut progress_at = tokio::time::Instant::now();
            let mut idle = 0;
            let job = transfer(request, &torrent, limit);
            tokio::pin!(job);
            loop {
                if let Ok(result) = timeout(Duration::from_secs(3), &mut job).await {
                    return result;
                }
                let s = torrent.status()?;
                if s.progress_bytes > verified {
                    verified = s.progress_bytes;
                    progress_at = tokio::time::Instant::now();
                }
                ensure!(
                    progress_at.elapsed() < Duration::from_secs(if mirrored { 9 } else { 90 }),
                    "Время ожидания истекло"
                );
                let a = torrent.activity()?;
                if trace {
                    eprintln!(
                        "ZT transfer {label} audio={audio} bytes={} verified={} unchoked={} requests={} failures={} peers={:?}",
                        s.received_bytes,
                        s.progress_bytes,
                        a.unchoked,
                        a.requests,
                        a.handshake_failures,
                        a.connections
                            .iter()
                            .map(|p| p.transport)
                            .collect::<Vec<_>>()
                    );
                }
                if stalled(
                    &mut idle,
                    last == s.received_bytes && !s.finished && a.connections.is_empty(),
                ) {
                    ensure!(audio, "Нет соединения для загрузки обложки");
                    // A missed WebRTC offer can outlive our entire transfer deadline.
                    if trace {
                        eprintln!("ZT transfer {label} reconnect");
                    }
                    torrent.pause().await?;
                    torrent.resume().await?;
                }
                last = s.received_bytes;
            }
        };
        // Hand the live peer and verified pieces to playback instead of tearing them down.
        let mut interrupted = false;
        let result = tokio::select! {
            biased;
            _ = &mut interrupt => {
                interrupted = !audio && !warm || torrent.pause().await.is_ok();
                Err(anyhow::anyhow!("Отменено"))
            }
            result = transfer_job => result,
        };
        if trace {
            eprintln!("ZT transfer {label} audio={audio} done={}", result.is_ok());
        }
        if result.is_err() && !interrupted {
            torrent.remove().await?;
        } else {
            if mirrored {
                // Let the cancelled web seed worker exit before a new selection wakes it.
                tokio::task::yield_now().await;
            }
            // Verified pieces remain resident until the torrent is removed.
            let mut idle = self.idle.lock().await;
            idle.push_back((key, torrent, mirror));
            while idle.len() > 12
                || idle
                    .iter()
                    .filter_map(|(_, t, _)| t.status().ok())
                    .map(|s| s.progress_bytes)
                    .sum::<usize>()
                    > 24 << 20
            {
                if let Some((_, old, _)) = idle.pop_front() {
                    old.remove().await?;
                }
            }
        }
        result
    }
}

fn stalled(idle: &mut u8, disconnected: bool) -> bool {
    *idle = if disconnected { (*idle + 1) % 4 } else { 0 };
    disconnected && *idle == 0
}

#[test]
fn retry_only_after_four_disconnected_intervals() {
    let mut idle = 0;
    for offline in [true, true, true, false, true, true, true] {
        assert!(!stalled(&mut idle, offline));
    }
    assert!(stalled(&mut idle, true));
    assert!(!stalled(&mut idle, true));
}

async fn first_block(
    reader: &mut reader::Reader<'_>,
    demand: &mut mpsc::Receiver<usize>,
    torrent: &Torrent,
    registered: std::time::Instant,
    peer_ms: &mut i32,
) -> Result<Option<(usize, Vec<u8>)>> {
    let read = reader.next(demand);
    tokio::pin!(read);
    while *peer_ms < 0 {
        if torrent.status()?.peers > 0
            && torrent
                .activity()?
                .connections
                .iter()
                .any(|peer| peer.transport != "webseed")
        {
            *peer_ms = registered.elapsed().as_millis() as i32;
            break;
        }
        if let Ok(result) = timeout(Duration::from_millis(25), &mut read).await {
            return result;
        }
    }
    read.await
}

async fn transfer(request: Download, torrent: &Torrent, limit: usize) -> Result<Value> {
    let Download {
        mirror: _,
        progress,
        playing,
        path,
        variant: v,
        smaller,
        kind,
    } = request;
    let registered = std::time::Instant::now();
    let info = torrent.info()?;
    ensure!(
        matches!(info.version, Version::V2)
            && info.files.len() <= 256
            && discovery::trusted(&info.trackers),
        "Неожиданная раздача"
    );
    let file = info.files.get(v.index).context("Нет нужного файла")?;
    let expected = format!("{:04}.opus", v.index);
    ensure!(
        file.length == v.bytes
            && file
                .path
                .file_name()
                .is_some_and(|name| name == expected.as_str()),
        "Файл не совпадает с публикацией"
    );
    let mut index = match kind {
        Kind::Download | Kind::Warm => v.index,
        Kind::Artwork { thumbnail } => {
            let slot = usize::from(thumbnail);
            let Some(index) = [picture::NAMES[slot], picture::LEGACY[slot]]
                .into_iter()
                .find_map(|name| {
                    let target = file.path.with_file_name(name);
                    info.files.iter().position(|f| f.path == target)
                })
            else {
                return Ok(json!({"missing":true}));
            };
            ensure!(
                (20..=limit).contains(&info.files[index].length),
                "Неверный размер обложки"
            );
            index
        }
    };
    torrent.select_files([index]).await?;
    if matches!(kind, Kind::Warm) {
        let prefix = file.length.min(128 << 10);
        let tail = (file.offset + prefix).div_ceil(info.piece_size);
        let end = (file.offset + file.length).div_ceil(info.piece_size);
        if tail < end {
            torrent.select_pieces(tail..=end - 1, None).await?;
        }
        let status = torrent.status()?;
        if status.paused && !status.finished {
            torrent.resume().await?;
        }
        let bytes = torrent.read(index, 0, prefix).await?;
        ensure!(
            bytes.len() == prefix && bytes.starts_with(b"OggS") && &bytes[28..36] == b"OpusHead",
            "Ожидался Ogg Opus"
        );
        if !status.paused || !status.finished {
            torrent.pause().await?;
        }
        return Ok(json!({"index":index}));
    }
    if torrent.status()?.paused {
        torrent.resume().await?;
    }
    let (requests, mut demand) = mpsc::channel(8);
    let audio = matches!(kind, Kind::Download);
    let start = |index, rate| {
        if audio && playing {
            requests.try_send(0)?;
        }
        reader::Reader::new(
            torrent,
            &info,
            index,
            if audio && rate <= 512 { rate } else { 0 },
        )
    };
    let mut reader = start(index, v.rate)?;
    // Sample only until the first verified block. A cache or web seed may
    // deliver it without any observable peer connection.
    let mut peer_ms = -1;
    let mut first = None;
    if audio {
        let compact = smaller
            .iter()
            .filter(|alt| {
                alt.hash == v.hash
                    && alt.format == "opus"
                    && (47..v.bytes).contains(&alt.bytes)
                    && info.files.get(alt.index).is_some_and(|other| {
                        other.length == alt.bytes
                            && other.path
                                == file.path.with_file_name(format!("{:04}.opus", alt.index))
                    })
            })
            .min_by_key(|alt| alt.bytes);
        // Pin one Ogg stream before handing any bytes to the decoder.
        if let Some(alt) = compact {
            match timeout(
                Duration::from_secs(4),
                first_block(&mut reader, &mut demand, torrent, registered, &mut peer_ms),
            )
            .await
            {
                Ok(chunk) => first = chunk?,
                Err(_) => {
                    index = alt.index;
                    torrent.select_files([index]).await?;
                    reader = start(index, alt.rate)?;
                    if std::env::var_os("SIDEB_PROBE").is_some() {
                        eprintln!("ZT compact index={index}");
                    }
                }
            }
        }
    }
    let length = info.files[index].length;
    let tmp = tempfile::NamedTempFile::new_in(path.parent().context("missing parent")?)?;
    let _feed = progress.map(|(_, context)| {
        REQUESTS.lock().unwrap().insert(context, requests);
        Feed(context)
    });
    let mut block = match first {
        Some(data) => Some(data),
        None if progress.is_some() => {
            first_block(&mut reader, &mut demand, torrent, registered, &mut peer_ms).await?
        }
        None => reader.next(&mut demand).await?,
    };
    while let Some((offset, chunk)) = block {
        if offset == 0 {
            match kind {
                Kind::Download | Kind::Warm => ensure!(
                    chunk.starts_with(b"OggS") && &chunk[28..36] == b"OpusHead",
                    "Ожидался Ogg Opus"
                ),
                Kind::Artwork { .. } => ensure!(
                    picture::valid(
                        info.files[index]
                            .path
                            .to_str()
                            .context("invalid image path")?,
                        &chunk,
                        length
                    ),
                    "Неверный формат обложки"
                ),
            }
        }
        tmp.as_file().write_all_at(&chunk, offset as u64)?;
        if let Some((notify, context)) = progress {
            notify(
                context,
                tmp.as_raw_fd(),
                index,
                offset,
                chunk.len(),
                length,
                registered.elapsed().as_millis() as u32,
                peer_ms,
            );
        }
        block = reader.next(&mut demand).await?;
    }
    torrent.wait().await?;
    let status = torrent.status()?;
    ensure!(
        status.finished && status.uploaded_bytes == 0,
        "Ошибка передачи"
    );
    // A completed job backs off its seed for 180s. Park it between files
    // so the next selection can immediately contact the same peer.
    torrent.pause().await?;
    tmp.persist_noclobber(&path)?;
    Ok(json!({"path":path, "index":index}))
}

#[cfg(test)]
fn run(bytes: &[u8], progress: Option<(Progress, usize)>) -> Result<Value> {
    execute(bytes, progress, None)
}

fn execute(
    bytes: &[u8],
    progress: Option<(Progress, usize)>,
    preview: Option<(Preview, usize)>,
) -> Result<Value> {
    let mut cancelled = SESSION.subscribe();
    let session = cancelled.borrow().clone();
    let input: Value = serde_json::from_slice(bytes)?;
    let fast_start = input["utpFastStart"].as_bool().unwrap_or(true);
    let transfer = matches!(input["op"].as_str(), Some("download" | "warm" | "artwork"));
    let operation = async {
        if input["op"] == "search" {
            let text = input["text"].as_str().context("missing query")?.to_owned();
            let slot = READER.lock().unwrap().clone();
            return timeout(Duration::from_secs(20), async {
                let mut reader = slot.lock().await;
                if reader.is_none() {
                    *reader = Some(mesh_client::SearchReader::open(
                        &[],
                        std::path::Path::new(":memory:"),
                    )?);
                }
                reader
                    .as_mut()
                    .unwrap()
                    .search(text, |frame| {
                        if let Some((notify, context)) = preview {
                            let data = CString::new(frame.to_string()).expect("JSON escapes NUL");
                            notify(context, data.as_ptr());
                        }
                    })
                    .await
            })
            .await
            .context("Время ожидания истекло")?;
        }
        if input["op"] == "prefetch" {
            let hash = input["hash"]
                .as_str()
                .context("missing album hash")?
                .to_ascii_lowercase();
            metadata::check_hash(&hash)?;
            let engine = session
                .get_or_try_init(|| Engine::new(true, fast_start))
                .await?;
            let (_, tracks) = engine.metadata.fetch(&hash).await?;
            return Ok(json!({"previews":tracks}));
        }
        if input["op"] == "probe" {
            let hash = std::env::var("SIDEB_PROBE")?;
            if std::env::var_os("SIDEB_PROBE_MESH").is_some() {
                metadata::check_hash(&hash)?;
                let engine = session
                    .get_or_try_init(|| Engine::new(true, fast_start))
                    .await?;
                let start = std::time::Instant::now();
                let (raw, tracks) = engine.metadata.fetch(&hash).await?;
                let (cached, _) = engine.metadata.fetch(&hash).await?;
                ensure!(Arc::ptr_eq(&raw, &cached), "metadata cache miss");
                eprintln!(
                    "ZT probe SiftMesh verified previews={} bytes={} cached=true {:?}",
                    tracks.len(),
                    raw.len(),
                    start.elapsed()
                );
                return Ok(json!({}));
            }
            ensure!(
                hash.len() == 64 && hash.bytes().all(|b| b.is_ascii_hexdigit()),
                "Invalid probe hash"
            );
            let probe = async |tracker: String, tcp: bool| {
                let dir = tempfile::tempdir()?;
                let builder = Client::builder().download_dir(dir.path()).web_seeds(false);
                // Keep the plain TCP and uTP controls independent of production MSE.
                let builder = if tracker.starts_with("wss:") {
                    discovery::configure(builder, true)
                } else {
                    builder.trackers(true)
                };
                #[cfg(test)]
                let builder = if tracker.starts_with("wss:")
                    && std::env::var_os("SIDEB_TEST_TURN_STDIN").is_some()
                {
                    tests::with_turn(builder)?
                } else {
                    builder
                };
                let builder = if tcp
                    && tracker.starts_with("https:")
                    && std::env::var_os("SIDEB_PROBE_MSE").is_some()
                {
                    eprintln!("ZT probe TCP MSE required");
                    builder.require_tcp_encryption()
                } else {
                    builder
                };
                let client = builder
                    .utp_fast_start(fast_start)
                    .tcp(tcp)
                    .utp(!tcp)
                    .dht(false)
                    .download_only()
                    .build()
                    .await?;
                let uri = format!("{MAGNET}{hash}&tr={tracker}");
                let lookup = client.prepare_magnet(uri, None)?;
                let start = std::time::Instant::now();
                let result = timeout(Duration::from_secs(22), lookup.resolve()).await;
                let ok = matches!(result, Ok(Ok(_)));
                eprintln!(
                    "ZT probe {} tcp={} {:?} resolved={}",
                    tracker,
                    tcp,
                    start.elapsed(),
                    ok
                );
                Ok::<_, anyhow::Error>(ok)
            };
            let urls = discovery::trackers();
            if std::env::var_os("SIDEB_RTC_ONLY").is_some() {
                ensure!(
                    probe(urls[1].clone(), true).await?,
                    "WebRTC metadata failed"
                );
                return Ok(json!({}));
            }
            let (tcp, utp, rtc) = tokio::try_join!(
                probe(urls[0].clone(), true),
                probe(urls[0].clone(), false),
                probe(urls[1].clone(), true)
            )?;
            ensure!(tcp || utp || rtc, "No transport resolved metadata");
            return Ok(json!({}));
        }
        if transfer {
            let mut request: Download = serde_json::from_value(input)?;
            request.progress = progress;
            if request.mirror.as_ref().is_some_and(|m| !m.public) {
                return Engine::new(false, false)
                    .await?
                    .download(request, vec![])
                    .await;
            }
            let engine = session
                .get_or_try_init(|| Engine::new(true, fast_start))
                .await?;
            engine.download(request, vec![]).await
        } else {
            timeout(Duration::from_secs(20), mesh_client::query(input))
                .await
                .context("Время ожидания истекло")?
        }
    };
    RUNTIME
        .as_ref()
        .map_err(|e| anyhow::anyhow!("{e}"))?
        .block_on(async {
            tokio::select! {
                biased;
                _ = cancelled.changed()=>bail!("Отменено"),
                result=operation=>result,
            }
        })
}

#[unsafe(no_mangle)]
pub extern "C" fn sideb_guest_cancel() {
    *READER.lock().unwrap() = Default::default();
    SESSION.send_replace(Arc::new(OnceCell::new()));
}

/// # Safety
/// Pass a live NUL-terminated JSON string. Release the result once with sideb_guest_free.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn sideb_guest(
    input: *const c_char,
    notify: Option<Progress>,
    context: usize,
    preview: Option<Preview>,
) -> *mut c_char {
    let value = std::panic::catch_unwind(|| {
        ensure!(!input.is_null(), "Нет запроса");
        execute(
            unsafe { CStr::from_ptr(input) }.to_bytes(),
            notify.map(|f| (f, context)),
            preview.map(|f| (f, context)),
        )
    })
    .unwrap_or_else(|_| Err(anyhow::anyhow!("Ошибка сетевого клиента")))
    .unwrap_or_else(|e| json!({"error":e.to_string()}));
    CString::new(value.to_string())
        .expect("JSON escapes NUL")
        .into_raw()
}

/// # Safety
/// Only accepts an unreleased pointer returned by sideb_guest, or NULL.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn sideb_guest_free(response: *mut c_char) {
    if !response.is_null() {
        drop(unsafe { CString::from_raw(response) })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    pub(super) fn with_turn(
        builder: ztorrent_rust::ClientBuilder,
    ) -> Result<ztorrent_rust::ClientBuilder> {
        let mut auth = String::new();
        std::io::stdin().read_line(&mut auth)?;
        ensure!(
            auth.trim().contains(':') && !auth.contains('@'),
            "Expected URL-encoded TURN user:password on stdin"
        );
        let relay_only = std::env::var_os("SIDEB_PROBE").is_some()
            && std::env::var_os("SIDEB_TEST_RELAY_ONLY").is_some();
        Ok(builder.rtc_relay_only(relay_only).webrtc(vec![
            "stun:turn.z-torrent.xyz:3478".into(),
            format!("turn:{}@turn.z-torrent.xyz:3478", auth.trim()),
        ]))
    }

    #[tokio::test]
    #[ignore = "serve disposable WSS-only metadata with TURN credentials from stdin"]
    async fn relay_seed() -> Result<()> {
        let root = tempfile::tempdir()?;
        let dir = root.path().canonicalize()?;
        let path = dir.join("test.bin");
        std::fs::write(
            &path,
            format!("SideB test {:?}", std::time::SystemTime::now()).repeat(512),
        )?;
        let seed = with_turn(
            Client::builder()
                .download_dir(dir)
                .dht(false)
                .utp(false)
                .peer_exchange(false),
        )?
        .build()
        .await?;
        let torrent = seed
            .seed_with(path, Version::V2, vec![discovery::trackers()[1].clone()])
            .await?;
        let uri = torrent.magnet()?;
        let hash = uri
            .strip_prefix(MAGNET)
            .context("expected v2")?
            .split('&')
            .next()
            .unwrap();
        eprintln!("ZT synthetic {hash}");
        tokio::time::sleep(Duration::from_secs(110)).await;
        torrent.remove().await?;
        Ok(())
    }

    #[test]
    #[ignore = "set SIDEB_PROBE to a public v2 hash to compare tracker paths"]
    fn probe_metadata() -> Result<()> {
        run(br#"{"op":"probe"}"#, None)?;
        Ok(())
    }

    #[test]
    fn rejects_invalid_request_over_ffi() {
        let ptr = unsafe { sideb_guest(c"{\"op\":\"download\"}".as_ptr(), None, 0, None) };
        let reply: Value =
            serde_json::from_slice(unsafe { CStr::from_ptr(ptr) }.to_bytes()).unwrap();
        unsafe { sideb_guest_free(ptr) };
        assert!(reply["error"].is_string());
    }

    #[tokio::test]
    async fn preferred_tcp_interoperates_with_mse_and_plaintext_in_both_directions() -> Result<()> {
        for (preferred_seed, encrypted) in
            [(true, true), (true, false), (false, true), (false, false)]
        {
            let root = tempfile::tempdir()?;
            let reader = tempfile::tempdir()?;
            let local = || {
                Client::builder()
                    .listen(([127, 0, 0, 1], 0).into())
                    .dht(false)
                    .trackers(false)
                    .utp(false)
            };
            let preferred = local().prefer_tcp_encryption();
            let peer = if encrypted {
                local().require_tcp_encryption()
            } else {
                local()
            };
            let (seed, reader_builder) = if preferred_seed {
                (preferred, peer)
            } else {
                (peer, preferred)
            };
            let owner = seed.download_dir(root.path()).build().await?;
            let path = root.path().join("data");
            std::fs::write(&path, [7; 1024])?;
            let source = owner.seed_with(path, Version::V2, vec![]).await?;
            let client = reader_builder.download_dir(reader.path()).build().await?;
            let torrent = client
                .add_with(
                    source.metainfo()?.as_slice(),
                    AddOptions {
                        peers: vec![owner.local_addr()],
                        ..Default::default()
                    },
                )
                .await?;
            assert_eq!(
                timeout(Duration::from_secs(5), torrent.read(0, 0, 1024)).await??,
                [7; 1024]
            );
        }
        Ok(())
    }

    #[tokio::test]
    async fn download_only_serves_no_file_blocks() -> Result<()> {
        let temp = tempfile::tempdir()?;
        let root = temp.path().canonicalize()?;
        let reader = tempfile::tempdir()?;
        let local = || {
            Client::builder()
                .dht(false)
                .listen(([127, 0, 0, 1], 0).into())
                .trackers(false)
        };
        let owner = local().download_dir(&root).download_only().build().await?;
        let path = root.join("data");
        std::fs::write(&path, [1; 1024])?;
        let source = owner.seed_with(path, Version::V2, vec![]).await?;
        let client = local().download_dir(reader.path()).build().await?;
        let torrent = client
            .add_with(
                source.metainfo()?.as_slice(),
                AddOptions {
                    peers: vec![owner.local_addr()],
                    ..Default::default()
                },
            )
            .await?;
        timeout(Duration::from_secs(3), async {
            while source.activity()?.incoming == 0 {
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
            Ok::<_, anyhow::Error>(())
        })
        .await??;
        assert!(
            timeout(Duration::from_millis(500), torrent.read(0, 0, 1024))
                .await
                .is_err()
        );
        assert_eq!(source.status()?.uploaded_bytes, 0);
        Ok(())
    }

    #[tokio::test]
    async fn artwork_uses_only_the_requested_verified_file() -> Result<()> {
        check_artwork(
            "cover.webp",
            b"RIFF\x12\0\0\0WEBPVP8L\x06\0\0\0\x2f\0\0\0\0\0",
        )
        .await?;
        // 128x128 solid RGB, cjxl -d 1.5 --container=0.
        check_artwork(
            "cover.jxl",
            &[
                255, 10, 95, 64, 66, 113, 33, 1, 240, 0, 115, 106, 241, 18, 74, 76, 55, 223, 232,
                132, 225, 129, 132, 132, 0, 56, 96, 38, 222, 101, 198, 56, 13, 64, 153, 10, 64, 64,
                4, 108, 246, 158, 103, 20, 9, 145, 143, 185, 7, 161, 131, 16, 14, 56, 48, 131, 138,
                7, 0, 150, 22, 100, 14, 132, 93, 8, 135, 86, 146, 0,
            ],
        )
        .await
    }

    async fn check_artwork(name: &str, image: &[u8]) -> Result<()> {
        let temp = tempfile::tempdir()?;
        let root = temp.path().canonicalize()?;
        let album = root.join("album");
        std::fs::create_dir(&album)?;
        std::fs::write(album.join("0000.opus"), [0; 100])?;
        let seed = Client::builder()
            .download_dir(&root)
            .dht(false)
            .listen(([127, 0, 0, 1], 0).into())
            .trackers(false)
            .build()
            .await?;
        let path = root.join("saved.art");
        std::fs::write(album.join(name), image)?;
        let source = seed.seed_with(&album, Version::V2, vec![]).await?;
        let magnet = source.magnet()?;
        let request = |thumbnail: bool| {
            json!({"op":"artwork","thumbnail":thumbnail,"path":path,
            "variant":{"hash":magnet.strip_prefix(MAGNET).unwrap(),"index":0,
            "format":"opus","bytes":100}})
        };
        let engine = Engine::new(false, false).await?;
        let missing = timeout(
            Duration::from_secs(5),
            engine.download(
                serde_json::from_value(request(true))?,
                vec![seed.local_addr()],
            ),
        )
        .await??;
        assert_eq!(missing, json!({"missing":true}));
        assert!(!path.exists());
        // Subsequent calls on separate FFI threads must reuse the isolated, DHT-free client.
        SESSION.send_replace(Arc::new(OnceCell::new_with(Some(engine))));
        let call =
            |arg: Value| tokio::task::spawn_blocking(move || run(&serde_json::to_vec(&arg)?, None));
        let result = timeout(Duration::from_secs(5), async {
            call(request(true)).await??;
            call(request(false)).await??;
            Ok::<_, anyhow::Error>(())
        })
        .await;
        sideb_guest_cancel();
        assert!(SESSION.borrow().get().is_none());
        result??;
        assert_eq!(std::fs::read(path)?, image);
        assert_eq!(source.status()?.uploaded_bytes, image.len() as u64);
        Ok(())
    }

    #[tokio::test]
    async fn slow_peer_switches_to_smaller_verified_file() -> Result<()> {
        let root = tempfile::tempdir()?;
        let root = root.path().canonicalize()?;
        let album = root.join("album");
        std::fs::create_dir(&album)?;
        let mut data = vec![0; 3 << 20];
        data[..4].copy_from_slice(b"OggS");
        data[28..36].copy_from_slice(b"OpusHead");
        std::fs::write(album.join("0000.opus"), &data)?;
        let smaller = &data[..64 << 10];
        std::fs::write(album.join("0001.opus"), smaller)?;
        let seed = Client::builder()
            .download_dir(&root)
            .dht(false)
            .listen(([127, 0, 0, 1], 0).into())
            .trackers(false)
            .build()
            .await?;
        seed.set_limits(None, std::num::NonZeroU32::new(16 << 10))?;
        let torrent = seed.seed_with(album, Version::V2, vec![]).await?;
        let path = root.join("saved.opus");
        let hash = torrent.magnet()?.strip_prefix(MAGNET).unwrap().to_string();
        let req = serde_json::from_value(json!({"op":"download","path":path,
            "variant":{"hash":hash,"index":0,"format":"opus","bytes":data.len()},
            "smaller":[{"hash":hash,"index":1,"format":"opus","bytes":smaller.len()}]}))?;
        let reply = timeout(
            Duration::from_secs(24),
            Engine::new(false, false)
                .await?
                .download(req, vec![seed.local_addr()]),
        )
        .await??;
        assert_eq!(reply["index"], 1);
        assert_eq!(std::fs::read(path)?, smaller);
        assert!(torrent.status()?.uploaded_bytes < data.len() as u64);
        Ok(())
    }

    #[tokio::test]
    async fn audio_preempts_blocked_artwork_and_reuses_torrent() -> Result<()> {
        let root = tempfile::tempdir()?;
        let album = root.path().join("album");
        std::fs::create_dir(&album)?;
        std::fs::write(album.join("0000.opus"), [0; 100])?;
        std::fs::write(album.join("cover.webp"), [0; 100])?;
        let owner = Client::builder()
            .download_dir(root.path())
            .trackers(false)
            .dht(false)
            .build()
            .await?;
        let seed = owner.seed_with(album, Version::V2, vec![]).await?;
        let hash = seed.magnet()?.strip_prefix(MAGNET).unwrap().to_string();
        let engine = Engine::new(false, false).await?;
        let t = engine
            .client
            .add_with(
                seed.metainfo()?.as_slice(),
                AddOptions {
                    paused: true,
                    ..Default::default()
                },
            )
            .await?;
        engine.idle.lock().await.push_back((hash.clone(), t, None));
        let variant = json!({"hash":hash,"index":0,"format":"opus","bytes":100});
        let cover = engine.download(
            serde_json::from_value(json!({"op":"artwork","thumbnail":false,
            "path":root.path().join("art.art"),"variant":variant}))?,
            vec![],
        );
        extern "C" fn unused(
            _: usize,
            _: i32,
            _: usize,
            _: usize,
            _: usize,
            _: usize,
            _: u32,
            _: i32,
        ) {
        }
        sideb_guest_watch(43);
        let mut playing: Download = serde_json::from_value(json!({"op":"download",
            "path":root.path().join("play.opus"),"variant":variant}))?;
        playing.progress = Some((unused, 43));
        playing.playing = true;
        let _manual = engine.background.acquire().await?;
        let audio = engine.download(playing, vec![]);
        tokio::pin!(cover, audio);
        assert!(
            timeout(Duration::from_millis(100), &mut cover)
                .await
                .is_err()
        );
        assert!(
            timeout(Duration::from_millis(100), &mut audio)
                .await
                .is_err()
        );
        assert!(timeout(Duration::from_millis(500), cover).await?.is_err());
        assert!(
            timeout(Duration::from_millis(100), &mut audio)
                .await
                .is_err()
        );
        sideb_guest_stop(43);
        assert!(timeout(Duration::from_millis(500), audio).await?.is_err());
        assert!(engine.idle.lock().await[0].1.status()?.paused);
        assert!(!root.path().join("play.opus").exists());
        assert_eq!(engine.client.torrents().len(), 1);
        Ok(())
    }

    #[tokio::test]
    async fn web_seed_alone_and_peer_takeover() -> Result<()> {
        use base64::{Engine as _, engine::general_purpose::STANDARD};
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        let temp = tempfile::tempdir()?;
        let root = temp.path().canonicalize()?;
        let album = root.join("album");
        std::fs::create_dir(&album)?;
        let mut data = vec![0; 710000];
        data[300000..].fill(42);
        data[..4].copy_from_slice(b"OggS");
        data[28..36].copy_from_slice(b"OpusHead");
        std::fs::write(album.join("0000.opus"), &data)?;
        let owner = Client::builder()
            .download_dir(&root)
            .dht(false)
            .listen(([127, 0, 0, 1], 0).into())
            .trackers(false)
            .build()
            .await?;
        let torrent = owner.seed_with(album, Version::V2, vec![]).await?;
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await?;
        let addr = listener.local_addr()?;
        let bytes = data.clone();
        let server = tokio::spawn(async move {
            let mut served = 0;
            // The prefix and its continuation must share one HTTP connection.
            let (mut socket, _) = listener.accept().await.unwrap();
            while served <= bytes.len() {
                if served == bytes.len() {
                    (socket, _) = listener.accept().await.unwrap();
                }
                let mut buf = [0; 4096];
                let mut n = 0;
                while !buf[..n].ends_with(b"\r\n\r\n") {
                    let count = socket.read(&mut buf[n..]).await.unwrap();
                    assert!(count > 0);
                    n += count;
                }
                let request = String::from_utf8_lossy(&buf[..n]).to_ascii_lowercase();
                assert!(request.starts_with("get /seed/test/album/0000.opus "));
                let range = request
                    .lines()
                    .find_map(|l| l.strip_prefix("range: bytes="))
                    .unwrap();
                let (a, b) = range.split_once('-').unwrap();
                let (a, b) = (a.parse::<usize>().unwrap(), b.parse::<usize>().unwrap());
                socket.write_all(format!("HTTP/1.1 206 Partial Content\r\nContent-Range: bytes {a}-{b}/{}\r\nContent-Length: {}\r\nConnection: keep-alive\r\n\r\n", bytes.len(), b-a+1).as_bytes()).await.unwrap();
                socket.write_all(&bytes[a..=b]).await.unwrap();
                served += b - a + 1;
            }
        });
        let path = root.join("verified.opus");
        let http = Engine::new(false, false).await?;
        let mut session = None;
        for op in ["warm", "download"] {
            let req = serde_json::from_value(json!({
                "op":op,"path":path,
                "variant":{"hash":torrent.magnet()?.strip_prefix(MAGNET).unwrap(),"index":0,"format":"opus","bytes":data.len()},
                "mirror":{"public":false,"url":format!("http://{addr}/seed/test/"),"metainfo":STANDARD.encode(torrent.metainfo()?)}
            }))?;
            timeout(Duration::from_secs(8), http.download(req, vec![])).await??;
            let id = http.idle.lock().await[0].1.session_id();
            if let Some(first) = session {
                assert_eq!(id, first);
            }
            session = Some(id);
        }
        assert_eq!(std::fs::read(path)?, data);
        assert_eq!(torrent.status()?.uploaded_bytes, 0);

        // A second client gets exactly one piece before the HTTP listener closes.
        let engine = Engine::new(false, false).await?;
        let mirror = Mirror {
            metainfo: STANDARD.encode(torrent.metainfo()?),
            url: format!("http://{addr}/seed/test/"),
            public: false,
        };
        let magnet = torrent.magnet()?;
        let t = engine
            .open_mirror(magnet.strip_prefix(MAGNET).unwrap(), 0, &mirror)
            .await?;
        t.resume().await?;
        timeout(Duration::from_secs(5), server).await??;
        timeout(Duration::from_secs(5), t.read(0, 0, 1)).await??;
        assert!(t.status()?.progress_bytes < data.len());
        t.add_peer(owner.local_addr()).await?;
        let full = timeout(Duration::from_secs(8), t.read(0, 0, data.len())).await??;
        assert_eq!(&full[..], &data);
        assert!((1..data.len() as u64).contains(&torrent.status()?.uploaded_bytes));
        Ok(())
    }

    #[tokio::test]
    async fn verified_download_from_local_seed() -> Result<()> {
        use std::sync::atomic::{AtomicUsize, Ordering};
        static FIRST_WAIT: AtomicUsize = AtomicUsize::new(0);
        static FIRST: AtomicUsize = AtomicUsize::new(usize::MAX);
        static SECOND: AtomicUsize = AtomicUsize::new(0);
        extern "C" fn progress(
            context: usize,
            _: i32,
            _: usize,
            offset: usize,
            bytes: usize,
            length: usize,
            wait_ms: u32,
            peer_ms: i32,
        ) {
            if offset == 0 {
                FIRST_WAIT.store(
                    (wait_ms as i64 >= peer_ms as i64 && peer_ms >= -1) as usize,
                    Ordering::Relaxed,
                );
                FIRST.store(bytes, Ordering::Relaxed);
                sideb_guest_request(context, 64 << 10);
                sideb_guest_request(context, length - 1);
            } else {
                let _ = SECOND.compare_exchange(0, offset, Ordering::Relaxed, Ordering::Relaxed);
            }
        }
        let temp = tempfile::tempdir()?;
        let root = temp.path().canonicalize()?;
        let album = root.join("album");
        std::fs::create_dir(&album)?;
        let mut data = vec![0; 180000];
        data[..4].copy_from_slice(b"OggS");
        data[28..36].copy_from_slice(b"OpusHead");
        std::fs::write(album.join("0000.opus"), &data)?;
        let mut second = data.clone();
        second[100] = 23;
        std::fs::write(album.join("0001.opus"), &second)?;
        let seed = Client::builder()
            .download_dir(&root)
            .dht(false)
            .listen(([127, 0, 0, 1], 0).into())
            .trackers(false)
            .build()
            .await?;
        let torrent = seed
            .seed_with_piece_length(album, Version::V2, vec![], 32 << 10)
            .await?;
        let path = root.join("saved.opus");
        sideb_guest_watch(42);
        let req = Download {
            mirror: None,
            progress: Some((progress, 42)),
            playing: true,
            kind: Kind::Download,
            smaller: vec![],
            path: path.clone(),
            variant: Variant {
                hash: torrent.magnet()?.strip_prefix(MAGNET).unwrap().to_string(),
                index: 0,
                format: "opus".into(),
                rate: 160,
                bytes: data.len(),
            },
        };
        let engine = Engine::new(false, false).await?;
        let next_path = root.join("next.opus");
        let next = Download {
            mirror: None,
            progress: None,
            playing: false,
            path: next_path.clone(),
            kind: Kind::Download,
            smaller: vec![],
            variant: Variant {
                index: 1,
                hash: req.variant.hash.clone(),
                format: "opus".into(),
                rate: 160,
                bytes: second.len(),
            },
        };
        let warm = json!({"op":"warm","path":next_path,
            "variant":{"hash":req.variant.hash,"index":1,"format":"opus","bytes":second.len()}});
        engine
            .download(
                serde_json::from_value(warm.clone())?,
                vec![seed.local_addr()],
            )
            .await?;
        engine
            .download(serde_json::from_value(warm)?, vec![])
            .await?;
        assert!(!next_path.exists());
        assert_eq!(torrent.status()?.uploaded_bytes, 128 << 10);
        // Only the warm request can discover the seed. Both tracks reuse the same album.
        timeout(Duration::from_secs(10), async {
            tokio::try_join!(engine.download(req, vec![]), engine.download(next, vec![]))
        })
        .await??;
        sideb_guest_stop(42);
        assert_eq!(FIRST_WAIT.load(Ordering::Relaxed), 1);
        assert_eq!(FIRST.load(Ordering::Relaxed), 32 << 10);
        assert_eq!(SECOND.load(Ordering::Relaxed), 5 * (32 << 10));
        assert!(!REQUESTS.lock().unwrap().contains_key(&42));
        assert_eq!(std::fs::read(path)?, data);
        assert_eq!(std::fs::read(next_path)?, second);
        assert_eq!(engine.client.torrents().len(), 1);
        assert_eq!(
            torrent.status()?.uploaded_bytes,
            (data.len() + second.len()) as u64
        );
        Ok(())
    }
}

// Link the Swift recommendation bridge into the existing iOS static library.
pub use sideb_recommendations as recommendations;
