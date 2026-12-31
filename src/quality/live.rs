use super::{ffmpeg, mp4};
use anyhow::ensure;
use axum::{
    body::{Body, Bytes},
    http::{StatusCode, header},
    response::{IntoResponse, Response},
};
use std::{
    collections::HashMap,
    io,
    path::{Path, PathBuf},
    process::Stdio,
    sync::LazyLock,
    time::Duration,
};
use tokio::{
    fs::File,
    io::{AsyncReadExt, AsyncSeekExt, AsyncWriteExt},
    sync::{Mutex, Semaphore, watch},
};

struct Job {
    temp: PathBuf,
    written: watch::Receiver<u64>,
    playback: watch::Sender<bool>,
}
static JOBS: LazyLock<Mutex<HashMap<PathBuf, Job>>> = LazyLock::new(Default::default);
static SLOTS: Semaphore = Semaphore::const_new(2);
// Leave one encoder available for playback even during an album download.
static DOWNLOAD: Semaphore = Semaphore::const_new(1);
async fn background_slot(
    mut playback: watch::Receiver<bool>,
) -> Option<tokio::sync::SemaphorePermit<'static>> {
    if *playback.borrow() {
        return None;
    }
    tokio::select! {
        permit = DOWNLOAD.acquire() => permit.ok(),
        _ = playback.changed() => None,
    }
}

async fn produce(
    source: PathBuf,
    temp: &tempfile::NamedTempFile,
    layout: mp4::Layout,
    rate: u16,
    progress: &watch::Sender<u64>,
) -> anyhow::Result<()> {
    let mut dst = tokio::io::BufWriter::new(File::from_std(temp.reopen()?));
    let mut cmd = ffmpeg();
    // Bound end padding for encoder delay in the input. Reject shorter or
    // longer payloads instead of publishing a corrupt sample table.
    crate::cue::input(cmd.arg("-xerror"), &source, 0.).args([
        "-map",
        "0:a:0",
        "-ac",
        "2",
        "-ar",
        "48000",
        "-af",
        &format!(
            "aresample=48000,apad=pad_len=4800,atrim=end_sample={}",
            layout.samples
        ),
        "-c:a",
        "libopus",
        "-application",
        "audio",
        "-frame_duration",
        "20",
        "-vbr",
        "off",
        "-b:a",
        &format!("{rate}k"),
        "-flush_packets",
        "1",
        "-f",
        "data",
        "pipe:1",
    ]);
    let mut child = cmd.stdout(Stdio::piped()).spawn()?;
    let mut packets = child.stdout.take().unwrap();
    dst.write_all(&layout.header).await?;
    let mut written = layout.header.len() as u64;
    let mut buf = vec![0; 65536];
    loop {
        let n = packets.read(&mut buf).await?;
        if n == 0 {
            break;
        }
        written += n as u64;
        ensure!(written <= layout.total, "unexpected Opus packet size");
        dst.write_all(&buf[..n]).await?;
        if written < layout.total && written - *progress.borrow() >= 8192 {
            dst.flush().await?;
            progress.send_replace(written);
        }
    }
    dst.flush().await?;
    ensure!(
        child.wait().await?.success() && written == layout.total,
        "incomplete Opus stream"
    );
    Ok(())
}

async fn start(
    source: PathBuf,
    dest: PathBuf,
    temp: tempfile::NamedTempFile,
    layout: mp4::Layout,
    rate: u16,
    progress: watch::Sender<u64>,
    playback: watch::Receiver<bool>,
) {
    let background = background_slot(playback).await;
    let _slot = SLOTS.acquire().await.expect("encoder slots remain open");
    let total = layout.total;
    let result = tokio::time::timeout(
        Duration::from_secs(180),
        produce(source, &temp, layout, rate, &progress),
    )
    .await;
    drop(_slot);
    drop(background);
    let mut jobs = JOBS.lock().await;
    jobs.remove(&dest);
    match result {
        Ok(Ok(())) => {
            if let Err(e) = temp.persist(&dest) {
                eprintln!("Opus cache: {e}");
                return;
            }
            progress.send_replace(total);
        }
        other => {
            eprintln!("Opus stream: {other:?}");
            return;
        }
    }
    drop(jobs);
    if let Ok(Err(e)) = tokio::task::spawn_blocking(move || crate::catalog::trim_cache(&dest)).await
    {
        eprintln!("Opus cache cleanup: {e}");
    }
}

// A second container may reuse the packets only after successful publication.
pub(super) async fn pending(dest: &Path) -> Option<watch::Receiver<u64>> {
    JOBS.lock().await.get(dest).map(|job| job.written.clone())
}

// The producer outlives AVPlayer's two-byte probe. Each request gets an
// independent read cursor; a slow reader never holds up the encoder.
pub async fn response(
    source: &Path,
    dest: &Path,
    web: &Path,
    seconds: f64,
    rate: u16,
    req: &axum::http::HeaderMap,
    head: bool,
) -> anyhow::Result<Option<Response>> {
    let mut jobs = JOBS.lock().await;
    // A web encode finishing mid-stream must not replace the bytes already
    // promised to another reader of the same URL.
    if dest.is_file() || (!jobs.contains_key(dest) && web.is_file()) {
        return Ok(None);
    }
    let layout = mp4::layout(seconds, rate);
    let total = layout.total;
    let mut reply = Response::builder()
        .header(header::CONTENT_TYPE, "audio/mp4")
        .header(header::ACCEPT_RANGES, "bytes")
        .header(header::CACHE_CONTROL, "private, no-store");
    let (mut pos, end) = if let Some(value) = req.get(header::RANGE) {
        let range = value
            .to_str()
            .ok()
            .and_then(|v| http_range_header::parse_range_header(v).ok())
            .and_then(|r| r.validate(total).ok())
            .filter(|v| v.len() == 1)
            .and_then(|mut v| v.pop());
        let Some(range) = range else {
            return Ok(Some(
                (
                    StatusCode::RANGE_NOT_SATISFIABLE,
                    [(header::CONTENT_RANGE, format!("bytes */{total}"))],
                )
                    .into_response(),
            ));
        };
        let (a, b) = range.into_inner();
        reply = reply
            .status(206)
            .header(header::CONTENT_RANGE, format!("bytes {a}-{b}/{total}"));
        (a, b + 1)
    } else {
        (0, total)
    };
    reply = reply.header(header::CONTENT_LENGTH, end - pos);
    if head {
        return Ok(Some(reply.body(Body::empty())?));
    }
    let interactive = req.contains_key(header::RANGE) && !req.contains_key("x-sideb-download");
    if let Some(job) = jobs.get(dest) {
        if interactive {
            // Join and promote a queued download instead of encoding twice.
            job.playback.send_replace(true);
        }
    } else {
        if jobs.len() >= if interactive { 32 } else { 30 } {
            return Ok(Some(StatusCode::SERVICE_UNAVAILABLE.into_response()));
        }
        let temp = tempfile::NamedTempFile::new_in(dest.parent().unwrap())?;
        let (tx, rx) = watch::channel(0);
        let (playback, priority) = watch::channel(interactive);
        jobs.insert(
            dest.to_owned(),
            Job {
                temp: temp.path().to_owned(),
                written: rx,
                playback,
            },
        );
        tokio::spawn(start(
            source.to_owned(),
            dest.to_owned(),
            temp,
            layout,
            rate,
            tx,
            priority,
        ));
    }
    let job = &jobs[dest];
    let mut written = job.written.clone();
    let mut file = File::from_std(std::fs::File::open(&job.temp)?);
    drop(jobs);
    file.seek(io::SeekFrom::Start(pos)).await?;
    let body = async_stream::stream! {
        while pos < end {
            let ready = (*written.borrow_and_update()).min(end);
            if ready <= pos {
                if written.changed().await.is_err() {
                    yield Err(io::Error::other("Opus stream interrupted"));
                    break;
                }
                continue;
            }
            let mut chunk = vec![0; (ready - pos).min(65536) as usize];
            if let Err(e) = file.read_exact(&mut chunk).await {
                yield Err(e);
                break;
            }
            pos += chunk.len() as u64;
            yield Ok::<Bytes, io::Error>(Bytes::from(chunk));
        }
    };
    Ok(Some(reply.body(Body::from_stream(body))?))
}
