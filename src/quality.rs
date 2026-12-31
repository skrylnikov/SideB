mod live;
mod mp4;
use super::*;
use anyhow::ensure;
use std::{path::Path, time::Duration};
use tokio::{fs, process::Command, time::timeout};

pub const RATES: [u16; 8] = [24, 32, 48, 64, 80, 96, 128, 160];
pub fn rate(kind: &str) -> Option<u16> {
    let n = kind.strip_prefix("opus")?.parse().ok()?;
    RATES.contains(&n).then_some(n)
}
fn ffmpeg() -> Command {
    let mut c = Command::new("ffmpeg");
    c.kill_on_drop(true).args([
        "-nostdin",
        "-hide_banner",
        "-v",
        "error",
        "-y",
        "-threads",
        "1",
        "-protocol_whitelist",
        "file",
        "-format_whitelist",
        "flac,ogg,mp3,mov,mp4,m4a,3gp,3g2,mj2,ape,wv,wav",
    ]);
    c
}
async fn run(c: &mut Command) -> anyhow::Result<Vec<u8>> {
    let out = timeout(Duration::from_secs(180), c.output()).await??;
    ensure!(
        out.status.success(),
        "FFmpeg {}: {}",
        out.status,
        String::from_utf8_lossy(&out.stderr)
            .chars()
            .take(500)
            .collect::<String>()
    );
    Ok(out.stdout)
}
pub async fn lossless(path: &Path, target: &Path) -> anyhow::Result<()> {
    ensure!(cue::source(path) != path, "missing CUE image");
    let tmp = tempfile::NamedTempFile::new_in(target.parent().unwrap())?;
    run(cue::input(&mut ffmpeg(), path, 0.)
        .args([
            "-map",
            "0:a:0",
            "-map_metadata",
            "-1",
            "-map_chapters",
            "-1",
            "-c:a",
            "flac",
            "-f",
            "flac",
        ])
        .arg(tmp.path()))
    .await?;
    ensure!(tmp.as_file().metadata()?.len() > 0, "empty track");
    tmp.persist(target)?;
    Ok(())
}

pub async fn encode(path: &Path, target: &Path, k: u16) -> anyhow::Result<()> {
    ensure!(RATES.contains(&k), "invalid profile");
    run(cue::input(&mut ffmpeg(), path, 0.)
        .args([
            "-map",
            "0:a:0",
            "-ac",
            "2",
            "-ar",
            "48000",
            "-map_metadata",
            if cue::source(path) == path { "0" } else { "-1" },
            "-c:a",
            "libopus",
            "-b:a",
            &format!("{k}k"),
            "-fflags",
            "+bitexact",
            "-flags:a",
            "+bitexact",
            "-f",
            "opus",
        ])
        .arg(target))
    .await?;
    ensure!(fs::metadata(target).await?.len() > 0, "empty output");
    Ok(())
}
static ENCODER: Mutex<()> = Mutex::const_new(());
// Only serialize preparation of matching profiles. Never hold this lock
// while an HTTP reader is consuming a live response.
fn profile_lock(dest: &Path) -> &'static Mutex<()> {
    use std::hash::{DefaultHasher, Hash, Hasher};
    static LOCKS: [Mutex<()>; 256] = [const { Mutex::const_new(()) }; 256];
    let mut hash = DefaultHasher::new();
    dest.hash(&mut hash);
    &LOCKS[hash.finish() as usize % LOCKS.len()]
}

fn outputs(root: &Path, id: &str, stamp: &str, k: u16) -> (PathBuf, PathBuf) {
    (
        root.join(format!("{id}-{stamp}-v1-{k}.opus")),
        root.join(format!("{id}-{stamp}-apple-v1-{k}.m4a")),
    )
}

async fn wrap_ogg(apple: &Path, original: &Path, target: &Path) -> anyhow::Result<()> {
    // MP4 has no library tags. Read metadata from the original, but map only
    // the already encoded Opus audio from input zero.
    run(ffmpeg()
        .arg("-xerror")
        .arg("-i")
        .arg(apple)
        .arg("-i")
        .arg(original)
        .args([
            "-map",
            "0:a:0",
            "-map_metadata",
            "1",
            "-map_metadata:s:a",
            "1:s:a:0",
            "-c:a",
            "copy",
            "-fflags",
            "+bitexact",
            "-f",
            "opus",
        ])
        .arg(target))
    .await?;
    ensure!(fs::metadata(target).await?.len() > 0, "empty Opus remux");
    Ok(())
}

pub async fn serve_ogg(
    s: &App,
    id: &str,
    stamp: &str,
    path: &Path,
    k: u16,
    req: Request,
) -> anyhow::Result<Response> {
    let root = s.data.join("cache").canonicalize()?;
    let (key, apple) = outputs(&root, id, stamp, k);
    ogg(&root, id, stamp, path, k, None).await?;
    // A publish/revoke can move the file. Resolve it again under the lock
    // and open it before allowing another rename. The body keeps its own fd.
    let _guard = profile_lock(&apple).lock().await;
    Ok(tower_http::services::ServeFile::new(location(&key))
        .try_call(req)
        .await
        .unwrap()
        .into_response())
}

// A seed must own its only directory entry (Z-Torrent checks nlink).
// Readers resolve the cache key to its current owner, never to a symlink.
static SEEDS: std::sync::LazyLock<std::sync::Mutex<std::collections::HashMap<PathBuf, PathBuf>>> =
    std::sync::LazyLock::new(Default::default);

fn location(key: &Path) -> PathBuf {
    SEEDS
        .lock()
        .unwrap()
        .get(key)
        .cloned()
        .unwrap_or_else(|| key.to_owned())
}

#[cfg(unix)]
pub(crate) struct SeedFile {
    key: PathBuf,
    apple: PathBuf,
    file: PathBuf,
}
#[cfg(unix)]
impl SeedFile {
    pub fn activate(&self) {
        SEEDS
            .lock()
            .unwrap()
            .insert(self.key.clone(), self.file.clone());
    }

    pub async fn release(self) -> anyhow::Result<()> {
        let _guard = profile_lock(&self.apple).lock().await;
        move_profile(&self.file, &self.key).await?;
        SEEDS.lock().unwrap().remove(&self.key);
        Ok(())
    }
}
#[cfg(unix)]
impl Drop for SeedFile {
    fn drop(&mut self) {
        let mut seeds = SEEDS.lock().unwrap();
        if seeds.get(&self.key) == Some(&self.file) {
            seeds.remove(&self.key);
        }
    }
}

// Stage next to the destination so readers never see an incomplete profile.
pub(crate) async fn copy_private(from: &Path, to: &Path, expected: u64) -> std::io::Result<()> {
    use std::io::{Error, ErrorKind};
    let parent = to.parent().ok_or(ErrorKind::InvalidInput)?;
    let tmp = tempfile::NamedTempFile::new_in(parent)?;
    let mut input = fs::File::open(from).await?;
    let mut output = fs::File::from_std(tmp.as_file().try_clone()?);
    if tokio::io::copy(&mut input, &mut output).await? != expected {
        return Err(Error::new(ErrorKind::InvalidData, "source size changed"));
    }
    tokio::io::AsyncWriteExt::flush(&mut output).await?;
    output.sync_all().await?;
    drop(output);
    tmp.persist(to).map_err(|e| e.error)?;
    Ok(())
}

async fn move_profile(from: &Path, to: &Path) -> std::io::Result<()> {
    match fs::rename(from, to).await {
        Err(err) if err.kind() == std::io::ErrorKind::CrossesDevices => {
            copy_private(from, to, fs::metadata(from).await?.len()).await?;
            fs::remove_file(from).await
        }
        result => result,
    }
}

#[cfg(all(test, target_os = "linux"))]
#[tokio::test]
async fn profile_across_mounts() -> anyhow::Result<()> {
    use std::os::unix::fs::MetadataExt;
    let local = tempfile::tempdir_in("/tmp")?;
    let remote = tempfile::tempdir_in("/dev/shm")?;
    if local.path().metadata()?.dev() == remote.path().metadata()?.dev() {
        return Ok(());
    }
    let a = local.path().join("cached");
    let b = remote.path().join("seed");
    fs::write(&a, b"profile").await?;
    fs::write(&b, b"existing").await?;
    assert!(copy_private(&a, &b, 9).await.is_err());
    assert_eq!(fs::read(&b).await?, b"existing");
    for (from, to) in [(&a, &b), (&b, &a)] {
        move_profile(from, to).await?;
        assert!(!from.exists());
        assert_eq!(fs::read(to).await?, b"profile");
        assert_eq!(to.metadata()?.nlink(), 1);
    }
    Ok(())
}

async fn ogg(
    root: &Path,
    id: &str,
    stamp: &str,
    path: &Path,
    k: u16,
    seed: Option<(&Path, bool)>,
) -> anyhow::Result<PathBuf> {
    ensure!(RATES.contains(&k), "invalid profile");
    let (key, apple) = outputs(root, id, stamp, k);
    loop {
        let guard = profile_lock(&apple).lock().await;
        let cached = location(&key);
        if seed.is_none() && cached.is_file() {
            return Ok(cached);
        }
        ensure!(cached == key, "profile already seeded");
        let (target, restore) = seed.unwrap_or((&key, false));
        if !target.is_file() {
            if let Some(mut pending) = live::pending(&apple).await {
                drop(guard);
                while pending.changed().await.is_ok() {}
                continue;
            }
            if !restore && key.is_file() && target != key {
                match move_profile(&key, target).await {
                    Err(e) if e.kind() == std::io::ErrorKind::NotFound && !key.exists() => continue,
                    result => result?,
                }
            } else {
                let _encoder = ENCODER.lock().await;
                let tmp = tempfile::NamedTempFile::new_in(
                    target
                        .parent()
                        .ok_or_else(|| anyhow::anyhow!("missing profile directory"))?,
                )?;
                // Legacy approvals must regenerate the exact historical Ogg bytes.
                if !restore && apple.is_file() && cue::source(path) == path {
                    wrap_ogg(&apple, path, tmp.path()).await?;
                } else {
                    encode(path, tmp.path(), k).await?;
                }
                tmp.persist(target)?;
            }
        }
        if seed.is_some() {
            SEEDS.lock().unwrap().insert(key.clone(), target.to_owned());
        } else {
            let keep = target.to_owned();
            tokio::task::spawn_blocking(move || catalog::trim_cache(&keep)).await??;
        }
        return Ok(target.to_owned());
    }
}

// A replacement torrent reuses the already verified file. Switch readers only after commit.
#[cfg(unix)]
pub(crate) async fn link_seed(
    root: &Path,
    id: &str,
    stamp: &str,
    rate: u16,
    from: &Path,
    to: &Path,
) -> anyhow::Result<SeedFile> {
    let (key, apple) = outputs(&root.canonicalize()?, id, stamp, rate);
    let _guard = profile_lock(&apple).lock().await;
    ensure!(location(&key) == from, "seed profile changed");
    fs::hard_link(from, to).await?;
    Ok(SeedFile {
        key,
        apple,
        file: to.to_owned(),
    })
}

#[cfg(unix)]
pub(crate) async fn seed_file(
    root: &Path,
    id: &str,
    stamp: &str,
    path: &Path,
    k: u16,
    target: &Path,
    restore: bool,
) -> anyhow::Result<SeedFile> {
    fs::create_dir_all(root).await?;
    let root = root.canonicalize()?;
    let (key, apple) = outputs(&root, id, stamp, k);
    let file = ogg(&root, id, stamp, path, k, Some((target, restore))).await?;
    Ok(SeedFile { key, apple, file })
}

// AVFoundation seeks by the MP4 sample table. Preserve existing Opus packets
// whenever a suitable original or a pre-encoded web stream already exists.
pub async fn apple_opus(
    s: &App,
    id: &str,
    stamp: &str,
    original: &Path,
    rate: Option<u16>,
    seconds: f64,
    req: Request,
) -> anyhow::Result<Response> {
    let root = s.data.join("cache").canonicalize()?;
    let k = rate.unwrap_or_default();
    let (web, dest) = outputs(&root, id, stamp, k);
    let guard = profile_lock(&dest).lock().await;
    let web = location(&web);
    if let Some(rate) = rate
        && (1.0..=14400.0).contains(&seconds)
        && !dest.is_file()
        && let Some(reply) = live::response(
            original,
            &dest,
            &web,
            seconds,
            rate,
            req.headers(),
            req.method() == "HEAD",
        )
        .await?
    {
        return Ok(reply);
    }
    if !dest.is_file() {
        let _guard = ENCODER.lock().await;
        if !dest.is_file() {
            apple_file(original, rate, &web, &dest).await?;
        }
    }
    drop(guard);
    let mut reply = tower_http::services::ServeFile::new(dest)
        .try_call(req)
        .await
        .unwrap()
        .into_response();
    reply.headers_mut().insert(
        "content-type",
        axum::http::HeaderValue::from_static("audio/mp4"),
    );
    Ok(reply)
}
async fn apple_file(
    original: &Path,
    rate: Option<u16>,
    web: &Path,
    dest: &Path,
) -> anyhow::Result<()> {
    let root = dest.parent().unwrap();
    let k = rate.unwrap_or_default();
    let reuse = rate.is_some() && web.is_file();
    let mut cmd = ffmpeg();
    cue::input(&mut cmd, if reuse { web } else { original }, 0.).args([
        "-map",
        "0:a:0",
        "-map_metadata",
        "-1",
    ]);
    if rate.is_none() || reuse {
        cmd.args(["-c:a", "copy"]);
    } else {
        ensure!(RATES.contains(&k), "invalid profile");
        cmd.args([
            "-ac",
            "2",
            "-ar",
            "48000",
            "-c:a",
            "libopus",
            "-b:a",
            &format!("{k}k"),
        ]);
    }
    let tmp = tempfile::NamedTempFile::new_in(root)?;
    run(cmd
        .args(["-movflags", "+faststart", "-f", "mp4"])
        .arg(tmp.path()))
    .await?;
    ensure!(tmp.as_file().metadata()?.len() > 0, "empty Opus stream");
    tmp.persist(dest)?;
    let keep = dest.to_owned();
    tokio::task::spawn_blocking(move || catalog::trim_cache(&keep)).await??;
    Ok(())
}

pub async fn lab(
    State(s): State<App>,
    Query(params): Query<std::collections::HashMap<String, String>>,
) -> Result<Response> {
    let mp3 = params.get("source").is_some_and(|s| s == "mp3");
    let rows=sqlx::query_as::<_,(String,String,String)>("SELECT f.id,coalesce(o.path,f.path),metadata FROM catalog_files f LEFT JOIN track_originals o ON o.file_id=f.id WHERE tags->>'duration'>=32 AND (?=0 OR (tags->>'format'='mp3' AND o.path IS NULL)) ORDER BY (o.path IS NOT NULL OR tags->>'format'='flac') DESC, random() LIMIT 100").bind(mp3).fetch_all(&s.db).await?;
    let mut tracks: Vec<Value> = vec![];
    let mut artists = std::collections::HashSet::new();
    let mut rest = vec![];
    for (id, path, raw) in rows.into_iter().take(if mp3 { 20 } else { 100 }) {
        let t: Value = serde_json::from_str(&raw)?;
        let artist = t["artist"].as_str().unwrap_or_default();
        let Ok(m) = fs::metadata(&path).await else {
            continue;
        };
        let d = t["duration"].as_f64().unwrap_or_default();
        let lossless = Path::new(&path)
            .extension()
            .is_some_and(|ext| ext.eq_ignore_ascii_case("flac"));
        if !lossless && !tracks.is_empty() && tracks[0]["lossless"] == true {
            break;
        }
        let rate = if mp3 {
            let Ok(info) = catalog::inspect(Path::new(&path)).await else {
                continue;
            };
            info["bitrate"].as_u64().unwrap_or_default() / 1000
        } else {
            0
        };
        let item = json!({"kbps":rate,"lossless":lossless,"id":id,"title":format!("{} — {}",artist,t["title"].as_str().unwrap_or_default()),"duration":d,"original":m.len(),"offset":offset(d)+0.5});
        if (!mp3 || rate >= 240) && artists.insert(artist.to_owned()) {
            tracks.push(item)
        } else {
            rest.push(item)
        }
        if tracks.len() == 5 {
            break;
        }
    }
    if mp3 {
        rest.sort_by_key(|t| std::cmp::Reverse(t["kbps"].as_u64()));
    }
    tracks.extend(rest.into_iter().take(5 - tracks.len()));
    if tracks.is_empty() && mp3 {
        return Ok(axum::response::Html("<body style='background:#111316;color:white;font:18px system-ui;padding:30px'>Для этого сравнения нужен MP3 длительностью от 32 секунд.</body>").into_response());
    }
    if tracks.is_empty() {
        return Ok(axum::response::Html("<body style='background:#111316;color:white;font:18px system-ui;padding:30px'>Для теста добавьте в библиотеку хотя бы один трек длительностью от 32 секунд.</body>").into_response());
    }
    let report =
        json!({"live":true,"mp3":mp3,"tracks":tracks,"seconds":30,"rate":48000,"rates":RATES});
    Ok(axum::response::Html(
        include_str!("../research/codec_lab.html")
            .replace("/*REPORT*/", &report.to_string().replace('<', "\\u003c")),
    )
    .into_response())
}
fn offset(d: f64) -> f64 {
    (d * 0.4).min(d - 31.).max(0.)
}
static LAB: Mutex<()> = Mutex::const_new(());
pub async fn clip(
    State(s): State<App>,
    AxPath((id, kind)): AxPath<(String, String)>,
) -> Result<Response> {
    let Some((path,d))=sqlx::query_as::<_,(String,f64)>("SELECT coalesce(o.path,f.path),CAST(tags->>'duration' AS REAL) FROM catalog_files f LEFT JOIN track_originals o ON o.file_id=f.id WHERE f.id=? AND tags->>'duration'>=32").bind(id).fetch_optional(&s.db).await? else{return Ok(StatusCode::NOT_FOUND.into_response())};
    let path = Path::new(&path);
    if cue::source(path).canonicalize()? != cue::source(path) {
        return Ok(StatusCode::FORBIDDEN.into_response());
    }
    let _lock = LAB.lock().await;
    let tmp = tempfile::tempdir()?;
    let wav = tmp.path().join("input.wav");
    let opus = tmp.path().join("clip.opus");
    let k = rate(&kind);
    if k.is_none() && kind != "original" {
        return Ok(StatusCode::BAD_REQUEST.into_response());
    }
    let mut c = ffmpeg();
    cue::input(&mut c, path, offset(d))
        .args([
            "-map",
            "0:a:0",
            "-t",
            "31",
            "-ar",
            "48000",
            "-ac",
            "2",
            "-map_metadata",
            "-1",
            "-c:a",
            "pcm_f32le",
        ])
        .arg(&wav);
    run(&mut c).await?;
    let input = if let Some(k) = k {
        encode(&wav, &opus, k).await?;
        &opus
    } else {
        &wav
    };
    let bytes = run(ffmpeg().arg("-i").arg(input).args([
        "-ss",
        "0.5",
        "-t",
        "30",
        "-af",
        "volume=0.25",
        "-sample_fmt",
        "s32",
        "-bits_per_raw_sample",
        "24",
        "-f",
        "flac",
        "pipe:1",
    ]))
    .await?;
    Ok((
        [
            ("content-type", "audio/flac"),
            ("cache-control", "private, no-store"),
        ],
        bytes,
    )
        .into_response())
}
