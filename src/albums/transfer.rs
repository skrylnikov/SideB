use super::*;
use axum::body::Body;
use std::os::unix::fs::FileExt;
use std::sync::Arc;
use tokio::io::AsyncSeekExt;
use tokio::sync::{mpsc, watch};

const BLOCK: usize = 64 << 10;
const IDLE: Duration = Duration::from_secs(60);

#[derive(Clone, Default)]
pub(super) struct Progress {
    path: PathBuf,
    file: Option<Arc<std::fs::File>>,
    block_size: usize,
    blocks: Vec<bool>,
    requests: Option<mpsc::Sender<usize>>,
    length: usize,
    done: bool,
    failed: bool,
}
impl Progress {
    fn ready(&self, block: usize) -> bool {
        self.done || self.blocks.get(block) == Some(&true)
    }
}
type Handle = watch::Receiver<Progress>;
static ACTIVE: LazyLock<Mutex<HashMap<PathBuf, Handle>>> = LazyLock::new(Default::default);
const CONCURRENT: usize = 2;
static SLOTS: tokio::sync::Semaphore = tokio::sync::Semaphore::const_new(CONCURRENT);

// select_files replaces the whole selection. Concurrent bitrate candidates
// need exclusive clients, but sequential tracks can reuse the previous swarm.
struct Swarm {
    owner: Client,
    download: ztorrent_rust::Torrent,
    dir: tempfile::TempDir,
    hash: String,
    parked: Instant,
}
static PARKED: LazyLock<Mutex<HashMap<(PathBuf, bool), Swarm>>> = LazyLock::new(Default::default);

pub(super) async fn receive(
    root: &Path,
    v: &Variant,
    key: &str,
    tx: watch::Sender<Progress>,
    public: bool,
    peers: Vec<SocketAddr>,
) -> Result<PathBuf> {
    let start = std::time::Instant::now();
    let hash = &v.hash;
    let index = v.index;
    ensure!(valid_hash(hash) && index < 256, "invalid reference");
    let pool = (root.to_owned(), public);
    let cached = PARKED.lock().await.remove(&pool);
    let mut swarm = match cached {
        Some(swarm) if swarm.hash == *hash => {
            swarm.download.select_files([index]).await?;
            for peer in peers {
                swarm.download.add_peer(peer).await?;
            }
            swarm
        }
        cached => {
            let (owner, dir) = if let Some(old) = cached {
                old.download.remove().await?;
                (old.owner, old.dir)
            } else {
                let dir = tempfile::Builder::new().prefix("get-").tempdir_in(root)?;
                (client(dir.path(), public, true, 0).await?, dir)
            };
            let uri = discovery::magnet(hash, public);
            let download = timeout(
                Duration::from_secs(18),
                owner.add_with(
                    uri.as_str(),
                    AddOptions {
                        only_files: Some(vec![index]),
                        paused: true,
                        peers,
                        ..Default::default()
                    },
                ),
            )
            .await??;
            Swarm {
                owner,
                download,
                dir,
                hash: hash.clone(),
                parked: start,
            }
        }
    };
    let download = &swarm.download;
    let info = download.info()?;
    ensure!(
        matches!(info.version, Version::V2)
            && info.files.len() <= 256
            && discovery::trusted(&info.trackers),
        "unexpected torrent"
    );
    let selected = index;
    ensure!(index < info.files.len(), "missing file");
    let file = &info.files[selected];
    let ext = file
        .path
        .extension()
        .and_then(|e| e.to_str())
        .context("missing extension")?;
    ensure!(
        v.valid_size(file.length) && FORMATS.contains(&ext),
        "invalid track"
    );
    ensure!(
        v.legacy() || file.path.file_name().unwrap() == v.name().as_str(),
        "mismatched variant"
    );
    let tmp = swarm.dir.path().join("verified");
    let mut out = fs::File::create(&tmp).await?;
    let dest = root.join(format!("{key}.{ext}"));
    let fd = Arc::new(std::fs::File::open(&tmp)?);
    let received = download.status()?.received_bytes;
    download.resume().await?;
    let (requests, mut demand) = mpsc::channel::<usize>(32);
    let mut reader = reader::Reader::new(download, &info, selected, v.rate)?;
    let block_size = reader.block_size;
    let count = file.length.div_ceil(block_size);
    tx.send_replace(Progress {
        path: dest.clone(),
        file: Some(fd),
        length: file.length,
        block_size,
        blocks: vec![false; count],
        requests: Some(requests),
        ..Default::default()
    });
    let mut written = 0;
    while let Some((offset, data)) = timeout(IDLE, reader.next(&mut demand)).await?? {
        out.seek(std::io::SeekFrom::Start(offset as u64)).await?;
        out.write_all(&data).await?;
        out.flush().await?;
        written += data.len();
        tx.send_modify(|p| p.blocks[offset / block_size] = true);
    }
    timeout(IDLE, download.wait()).await??;
    let status = download.status()?;
    ensure!(
        status.finished && written == file.length,
        "incomplete transfer"
    );
    fs::rename(tmp, &dest).await?;
    if status.received_bytes > received {
        variants::measured(hash, written, start.elapsed().as_secs_f64());
    }
    tx.send_modify(|p| {
        p.done = true;
        p.requests = None;
    });
    drop(reader);
    // Leave room for a maximum-sized track in the same RAM client.
    if status.progress_bytes <= 16 << 20 && download.pause().await.is_ok() {
        let parked = Instant::now();
        swarm.parked = parked;
        PARKED.lock().await.insert(pool.clone(), swarm);
        tokio::spawn(async move {
            tokio::time::sleep(IDLE).await;
            let mut parked_swarms = PARKED.lock().await;
            if parked_swarms.get(&pool).is_some_and(|s| s.parked == parked) {
                let old = parked_swarms.remove(&pool).unwrap();
                drop(parked_swarms);
                old.owner.close().await;
            }
        });
    } else {
        swarm.owner.close().await;
    }
    Ok(dest)
}

fn abandoned(tx: &watch::Sender<Progress>, unused: usize, active: usize) -> bool {
    // The registry itself owns one receiver. A save or HTTP reader owns another.
    tx.receiver_count() == 1 && (!tx.borrow().ready(0) || (unused >= 5 && active > CONCURRENT))
}

pub(super) async fn fetch(root: &Path, v: &Variant, key: &str) -> Result<Handle> {
    let mut active = ACTIVE.lock().await;
    let token = root.join(key);
    if let Some(rx) = active.get(&token) {
        return Ok(rx.clone());
    }
    let (tx, rx) = watch::channel(Progress::default());
    if let Some(path) = v.path_for_key(root, key)
        && let Ok(file) = std::fs::File::open(&path)
    {
        let length = file.metadata()?.len() as usize;
        ensure!(v.valid_size(length), "cache size mismatch");
        tx.send_replace(Progress {
            path,
            file: Some(Arc::new(file)),
            length,
            block_size: BLOCK,
            done: true,
            ..Default::default()
        });
        return Ok(rx);
    }
    ensure!(active.len() < 8, "busy");
    let v = v.clone();
    let (root, key) = (root.to_owned(), key.to_owned());
    active.insert(token.clone(), rx.clone());
    tokio::spawn(async move {
        let _slot = SLOTS.acquire().await.unwrap();
        // A queued candidate may have lost the race before a slot opened.
        if tx.receiver_count() == 1 {
            let mut active = ACTIVE.lock().await;
            if tx.receiver_count() == 1 {
                active.remove(&token);
                return;
            }
        }
        let transfer = timeout(
            Duration::from_secs(1800),
            receive(&root, &v, &key, tx.clone(), true, vec![]),
        );
        tokio::pin!(transfer);
        // Keep the transfer across redirects and short gaps between ranges.
        // Under load, an abandoned stream yields its slot to the queue.
        let mut unused = 0;
        let result = loop {
            tokio::select! {
                result = &mut transfer => break result,
                _ = tokio::time::sleep(Duration::from_millis(500)) => {
                    if tx.receiver_count() > 1 {
                        unused = 0;
                        continue;
                    }
                    unused += 1;
                    let mut active = ACTIVE.lock().await;
                    if abandoned(&tx, unused, active.len()) {
                        active.remove(&token);
                        return;
                    }
                }
            }
        };
        match result {
            Ok(Ok(path)) => {
                let _ = tokio::task::spawn_blocking(move || catalog::trim_cache(&path)).await;
            }
            e => {
                eprintln!("album transfer {e:?}");
                tx.send_modify(|p| p.failed = true);
            }
        }
        ACTIVE.lock().await.remove(&token);
    });
    Ok(rx)
}

pub(super) async fn is_ogg(mut rx: Handle) -> Result<bool> {
    let p = rx.wait_for(|p| p.file.is_some() || p.failed).await?;
    ensure!(!p.failed, "failed transfer");
    Ok(p.path.extension().is_some_and(|ext| ext == "opus"))
}
pub(super) async fn started(rx: &mut Handle) -> bool {
    if let Ok(p) = rx.wait_for(|p| p.failed || p.file.is_some()).await
        && !p.ready(0)
        && let Some(requests) = &p.requests
    {
        let _ = requests.try_send(0);
    }
    rx.wait_for(|p| p.failed || p.ready(0))
        .await
        .is_ok_and(|p| !p.failed)
}
pub(super) async fn complete(mut rx: Handle) -> Result<PathBuf> {
    let p = rx.wait_for(|p| p.done || p.failed).await?.clone();
    ensure!(p.done, "failed transfer");
    Ok(p.path)
}
pub(super) async fn response(mut rx: Handle, req: Request) -> Result<Response> {
    let p = rx.wait_for(|p| p.file.is_some() || p.failed).await?.clone();
    ensure!(!p.failed, "failed transfer");
    let file = p.file.context("file")?;
    let length = p.length;
    let mime = match p.path.extension().and_then(|e| e.to_str()) {
        Some("flac") => "audio/flac",
        Some("opus") => "audio/ogg",
        Some("m4a") => "audio/mp4",
        _ => "audio/mpeg",
    };
    let mut builder = Response::builder()
        .header("Content-Type", mime)
        .header("Accept-Ranges", "bytes")
        .header("X-Content-Type-Options", "nosniff");
    let range = if let Some(header) = req.headers().get("range") {
        let Some(r) = ztorrent_rust::file_byte_range(header.to_str()?, length) else {
            return Ok(builder
                .status(416)
                .header("Content-Range", format!("bytes */{length}"))
                .body(Body::empty())?);
        };
        builder = builder.status(206).header(
            "Content-Range",
            format!("bytes {}-{}/{length}", r.start, r.end - 1),
        );
        r
    } else {
        0..length
    };
    builder = builder.header("Content-Length", range.len());
    if req.method() == "HEAD" {
        return Ok(builder.body(Body::empty())?);
    }
    let body = async_stream::stream! {
        let mut cursor=range.start;
        while cursor<range.end{
            let block = cursor / p.block_size;
            let request = {
                let progress = rx.borrow();
                if progress.ready(block) { None } else { progress.requests.clone() }
            };
            if let Some(request) = request {
                // A closed channel can also mean the file just completed.
                let _ = request.send(cursor).await;
            }
            if !rx.wait_for(|p| p.ready(block) || p.failed).await.is_ok_and(|p| p.ready(block)) {
                yield Err(std::io::Error::other("transfer interrupted"));
                break;
            }
            let end = range.end.min((block + 1) * p.block_size);
            let fd=file.clone();
            let part=tokio::task::spawn_blocking(move||{
                let mut buf=vec![0;end-cursor];
                fd.read_exact_at(&mut buf,cursor as u64).map(|_|buf)
            }).await.unwrap_or_else(|e|Err(std::io::Error::other(e)));
            if part.is_err(){yield part;break}
            yield part;
            cursor=end;
        }
    };
    Ok(builder.body(Body::from_stream(body))?)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn only_abandoned_streams_yield_to_waiting_transfers() {
        let (tx, registry) = watch::channel(Progress::default());
        assert!(abandoned(&tx, 1, 1));
        tx.send_modify(|p| p.blocks.push(true));
        assert!(!abandoned(&tx, 1, 3));
        assert!(!abandoned(&tx, 5, 2));
        let saving = registry.clone();
        assert!(!abandoned(&tx, 5, 3));
        drop(saving);
        assert!(abandoned(&tx, 5, 3));
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn seek_over_missing_blocks() -> Result<()> {
        seek(false).await?;
        seek(true).await
    }

    async fn seek(with_rate: bool) -> Result<()> {
        let temp = tempfile::tempdir()?;
        let root = temp.path().canonicalize()?;
        let path = root.join("source.flac");
        let data: Vec<u8> = (0..64)
            .flat_map(|i| std::iter::repeat_n(i, BLOCK))
            .collect();
        fs::write(&path, &data).await?;
        let files = vec![(
            document("nas", "seek"),
            path.display().to_string(),
            catalog::file_stamp(&path.metadata()?)?,
            String::new(),
        )];
        let seed = client(&root, false, false, 0).await?;
        seed.set_limits(None, std::num::NonZeroU32::new(512 << 10))?;
        let profiles = Profiles {
            small_pieces: true,
            ..Default::default()
        };
        let album = publish(&root, &files, &seed, profiles, None).await?;
        let legacy =
            Offer::parse(&json!({"fields":{"btmh":album.hash()?, "file_index":0}})).unwrap();
        let mut rated = album.variants[0][0].clone();
        rated.rate = 1000;
        let v = if with_rate {
            &rated
        } else {
            &legacy.variants[0]
        };
        assert_eq!(v.legacy(), !with_rate);
        let peers = vec![SocketAddr::from(([127, 0, 0, 1], seed.local_addr().port()))];
        let (tx, mut rx) = watch::channel(Progress::default());
        let reader = async {
            ensure!(started(&mut rx).await, "no initial data");
            assert_eq!(rx.borrow().block_size, 32 << 10);
            let start = 58 * BLOCK - 4;
            let req = Request::builder()
                .header("range", format!("bytes={}-{}", start, start + 7))
                .body(Body::empty())?;
            let reply = response(rx.clone(), req).await?;
            assert_eq!(reply.status(), 206);
            let bytes = axum::body::to_bytes(reply.into_body(), 8).await?;
            assert_eq!(&bytes[..], &data[start..start + 8]);
            assert!(!rx.borrow().ready(40), "seek waited for the prefix");
            assert!(!root.join("jump.flac").exists());
            seed.set_limits(None, None)?;
            Ok::<_, anyhow::Error>(())
        };
        let (file, ()) = timeout(Duration::from_secs(30), async {
            tokio::try_join!(receive(&root, v, "jump", tx, false, peers), reader)
        })
        .await??;
        assert_eq!(fs::read(&file).await?, data);
        let cached = fetch(&root, v, "jump").await?;
        assert_eq!(complete(cached).await?, file);
        // No discovery or seed is available for this second read.
        seed.close().await;
        let (tx, _) = watch::channel(Progress::default());
        let again = timeout(
            Duration::from_secs(3),
            receive(&root, v, "again", tx, false, vec![]),
        )
        .await??;
        assert_eq!(fs::read(again).await?, data);
        PARKED.lock().await.remove(&(root, false));
        Ok(())
    }

    #[tokio::test]
    async fn range_before_completion() -> Result<()> {
        let t = tempfile::tempdir()?;
        let path = t.path().join("stream.opus");
        fs::write(&path, b"0123456789").await?;
        let (tx, rx) = watch::channel(Progress {
            path: path.clone(),
            file: Some(Arc::new(std::fs::File::open(&path)?)),
            block_size: BLOCK,
            blocks: vec![true, false],
            length: BLOCK + 1,
            ..Default::default()
        });
        let req = Request::builder()
            .header("range", "bytes=1-3")
            .body(Body::empty())?;
        let response = response(rx, req).await?;
        assert_eq!(response.status(), 206);
        assert_eq!(response.headers()["content-range"], "bytes 1-3/65537");
        let bytes = timeout(
            Duration::from_secs(2),
            axum::body::to_bytes(response.into_body(), 10),
        )
        .await??;
        assert_eq!(&bytes[..], b"123");
        assert!(!tx.borrow().done);
        Ok(())
    }
}
