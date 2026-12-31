use super::*;
use crate::colors::{self, Art};
use axum::body::Bytes;
use std::sync::Arc;
use tokio::sync::{OnceCell, Semaphore};

use super::picture::{LEGACY, NAMES};
use tokio::process::Command;

pub(super) fn pinned(folder: &Path) -> Result<[&'static str; 2]> {
    Ok(if folder.join(NAMES[0]).try_exists()? {
        NAMES
    } else {
        LEGACY
    })
}

pub(super) struct Image {
    data: Bytes,
    png: OnceCell<Bytes>,
    card: OnceCell<Box<Image>>,
}

impl Image {
    pub(super) fn new(data: Bytes) -> Self {
        Self {
            data,
            png: OnceCell::new(),
            card: OnceCell::new(),
        }
    }

    // Both sizes share one verified download of cover.jxl.
    async fn card(&self) -> Result<&Self> {
        if self.data.starts_with(b"RIFF") {
            return Ok(self);
        }
        let card = self
            .card
            .get_or_try_init(|| async {
                let png = decode(&self.data, 1000 * 1000).await?;
                let width =
                    u32::from_be_bytes(png.get(16..20).context("missing PNG width")?.try_into()?);
                if width <= 640 {
                    return Ok::<_, anyhow::Error>(Box::new(Self::new(self.data.clone())));
                }
                let _slot = SLOTS.acquire().await?;
                let dir = tempfile::tempdir()?;
                let file = dir.path().join("card.jxl");
                portraits::render(&png, &file, false, true).await?;
                Ok(Box::new(Self::new(fs::read(file).await?.into())))
            })
            .await?;
        Ok(card)
    }

    pub(super) async fn response(&self, headers: &axum::http::HeaderMap) -> Result<Response> {
        let accepts = headers
            .get("accept")
            .and_then(|v| v.to_str().ok())
            .unwrap_or_default();
        let (mime, data) = if self.data.starts_with(b"RIFF") {
            ("image/webp", &self.data)
        } else if accepts
            .split(',')
            .any(|v| v.trim().eq_ignore_ascii_case("image/jxl"))
        {
            ("image/jxl", &self.data)
        } else {
            (
                "image/png",
                self.png
                    .get_or_try_init(|| async {
                        timeout(Duration::from_secs(8), decode(&self.data, 1600 * 1600)).await?
                    })
                    .await?,
            )
        };
        Ok((
            [
                ("content-type", mime),
                ("vary", "Accept"),
                ("x-content-type-options", "nosniff"),
                ("cache-control", "private, max-age=300"),
            ],
            data.clone(),
        )
            .into_response())
    }
}

// Check dimensions before decoding for clients without JPEG XL.
pub(super) async fn decode(data: &[u8], max_pixels: u32) -> Result<Bytes> {
    let _slot = SLOTS.acquire().await?;
    let dir = tempfile::tempdir()?;
    let path = dir.path().join("input.jxl");
    fs::write(&path, data).await?;
    let info = Command::new("jxlinfo")
        .kill_on_drop(true)
        .arg(&path)
        .output()
        .await?;
    let text = std::str::from_utf8(&info.stdout)?;
    let dimensions = text
        .lines()
        .find_map(|line| line.strip_prefix("JPEG XL image, "))
        .and_then(|s| s.split_once(','))
        .and_then(|(size, _)| size.split_once('x'))
        .context("unexpected JPEG XL header")?;
    let w: u32 = dimensions.0.parse()?;
    let h: u32 = dimensions.1.parse()?;
    ensure!(
        info.status.success()
            && w.max(h) <= 16384
            && w.checked_mul(h)
                .is_some_and(|n| (1..=max_pixels).contains(&n)),
        "unexpected JPEG XL dimensions"
    );
    let out = dir.path().join("image.png");
    let status = Command::new("djxl")
        .kill_on_drop(true)
        .arg(path)
        .arg(&out)
        .args(["--quiet", "--num_threads=1"])
        .status()
        .await?;
    ensure!(
        status.success() && out.metadata()?.len() <= u64::from(max_pixels) * 5,
        "invalid JPEG XL"
    );
    Ok(fs::read(out).await?.into())
}

// All tracks of a release share one lookup. A verified absence is cacheable,
// a peer timeout is not. Keep artwork independent of the audio transfer slots.
type Picture = Arc<OnceCell<Option<Image>>>;
static PICTURES: LazyLock<Mutex<HashMap<String, Picture>>> = LazyLock::new(Default::default);
static SLOTS: Semaphore = Semaphore::const_new(2);
static FETCH: Semaphore = Semaphore::const_new(2);

async fn cached(key: String) -> Option<Picture> {
    let mut cache = PICTURES.lock().await;
    if cache.len() >= 64 && !cache.contains_key(&key) {
        if let Some(key) = cache
            .iter()
            .find(|(_, cell)| Arc::strong_count(cell) == 1)
            .map(|(key, _)| key.clone())
        {
            cache.remove(&key);
        } else {
            return None;
        }
    }
    Some(cache.entry(key).or_default().clone())
}

pub(crate) async fn local(
    s: &App,
    art: Art,
    source: &str,
    size: u16,
    headers: &axum::http::HeaderMap,
) -> Result<Response> {
    let name = format!("cover-{:x}-{size}.jxl", Sha256::digest(source));
    let file = s.data.join("cache").join(name);
    let Some(picture) = cached(file.display().to_string()).await else {
        return Ok(StatusCode::SERVICE_UNAVAILABLE.into_response());
    };
    let load = picture.get_or_try_init(|| async {
        if let Ok(bytes) = fs::read(&file).await {
            return Ok::<_, anyhow::Error>(Some(Image::new(bytes.into())));
        }
        let _slot = SLOTS.acquire().await?;
        let filter = format!(
            "scale=w='min(iw,{size})':h='min(ih,{size})':force_original_aspect_ratio=decrease:flags=lanczos"
        );
        let ppm = colors::frame(&s.db, art, &filter, "ppm").await?;
        let dir = tempfile::tempdir_in(file.parent().unwrap())?;
        let tmp = dir.path().join("cover.jxl");
        compress(&tmp, b"", &ppm, if size == 1000 { "2" } else { "1.5" }).await?;
        let bytes = fs::read(&tmp).await?;
        fs::rename(tmp, &file).await?;
        tokio::task::spawn_blocking(move || catalog::trim_cache(&file)).await??;
        Ok(Some(Image::new(bytes.into())))
    });
    let image = timeout(Duration::from_secs(30), load).await??;
    image
        .as_ref()
        .context("missing cover")?
        .response(headers)
        .await
}

pub(super) async fn remote(
    hash: &str,
    v: Option<&Variant>,
    size: u16,
    headers: &axum::http::HeaderMap,
) -> Response {
    let large = size >= 640;
    let Some(picture) = cached(format!("{}:{hash}:{large}", v.is_some())).await else {
        return StatusCode::SERVICE_UNAVAILABLE.into_response();
    };
    let load = async {
        let image = picture
            .get_or_try_init(|| async {
                let _slot = FETCH.acquire().await?;
                fetch_picture(hash, v, large, true, vec![])
                    .await
                    .map(|p| p.map(Image::new))
            })
            .await?;
        let Some(image) = image else {
            return Ok::<_, anyhow::Error>(StatusCode::NOT_FOUND.into_response());
        };
        let image = if size == 640 {
            image.card().await?
        } else {
            image
        };
        image.response(headers).await
    };
    match timeout(Duration::from_secs(25), load).await {
        Ok(Ok(response)) => response,
        Ok(Err(_)) => StatusCode::BAD_GATEWAY.into_response(),
        Err(_) => StatusCode::GATEWAY_TIMEOUT.into_response(),
    }
}

pub(super) async fn fetch_picture(
    hash: &str,
    v: Option<&Variant>,
    large: bool,
    public: bool,
    peers: Vec<SocketAddr>,
) -> Result<Option<Bytes>> {
    let dir = tempfile::tempdir()?;
    let bind = if public { [0; 4] } else { [127, 0, 0, 1] };
    let owner = discovery::configure(
        crate::jobs::Utp::apply(Client::builder())
            .download_dir(dir.path())
            .listen((bind, 0).into()),
        public,
    )
    .download_only()
    .peer_limit(8)
    .ram_bytes(8 << 20)
    .build()
    .await?;
    let uri = discovery::magnet(hash, public);
    let meta = if public && v.is_none() {
        mesh::community::metainfo(hash)
            .await
            .and_then(|m| Client::verified_v2_metainfo(&uri, &m).ok())
    } else {
        None
    };
    let source = match meta.as_deref() {
        Some(raw) => ztorrent_rust::TorrentSource::Metainfo(raw),
        None => ztorrent_rust::TorrentSource::Magnet(&uri),
    };
    let torrent = owner
        .add_with(
            source,
            AddOptions {
                paused: true,
                peers,
                only_files: Some(vec![v.map_or(0, |v| v.index)]),
                ..Default::default()
            },
        )
        .await?;
    let info = torrent.info()?;
    ensure!(
        matches!(info.version, Version::V2)
            && info.files.len() <= 256
            && discovery::trusted(&info.trackers),
        "unexpected torrent"
    );
    let anchor = if let Some(v) = v {
        let audio = info.files.get(v.index).context("missing track")?;
        ensure!(
            v.valid_size(audio.length)
                && audio
                    .path
                    .file_name()
                    .is_some_and(|n| n == v.name().as_str()),
            "mismatched track"
        );
        audio.path.as_path()
    } else {
        let file = info
            .files
            .iter()
            .find(|f| {
                f.path == Path::new("artist.json") || f.path == Path::new("artist/artist.json")
            })
            .context("missing artist manifest")?;
        ensure!(file.length <= 128 << 10, "oversize artist manifest");
        file.path.as_path()
    };
    let mut files = [
        (NAMES[1], 512 << 10),
        (LEGACY[1], 512 << 10),
        (NAMES[0], 4 << 20),
        (LEGACY[0], 4 << 20),
    ];
    if large && v.is_some() {
        files.rotate_left(2);
    }
    for (name, limit) in files {
        if v.is_none() && name != NAMES[1] {
            break;
        }
        let path = anchor.with_file_name(name);
        let Some(index) = info.files.iter().position(|f| f.path == path) else {
            continue;
        };
        let len = info.files[index].length;
        ensure!((20..=limit).contains(&len), "invalid image size");
        torrent.select_files([index]).await?;
        torrent.resume().await?;
        let data = torrent.read(index, 0, len).await?;
        ensure!(
            data.len() == len && picture::valid(name, &data, len),
            "invalid image"
        );
        return Ok(Some(data.into()));
    }
    Ok(None)
}

async fn source(db: &sqlx::SqlitePool, rows: &[Row]) -> Result<Option<Art>> {
    let mut release = None;
    for (_, path, _, raw) in rows {
        let tags: Value = serde_json::from_str(raw).unwrap_or_default();
        if tags["cover"] == true {
            return Ok(Some(Art::Embedded(path.into())));
        }
        if let Some(image) = catalog::folder_art(Path::new(path)) {
            return Ok(Some(Art::Folder(image)));
        }
        if release.is_none() {
            release = tags["release"].as_str().map(str::to_owned);
        }
    }
    if let Some(id) = release
        && sqlx::query_scalar::<_, bool>(
            "SELECT EXISTS(SELECT 1 FROM release_art WHERE release=? AND jpeg IS NOT NULL)",
        )
        .bind(&id)
        .fetch_one(db)
        .await?
    {
        return Ok(Some(Art::Remote(id)));
    }
    Ok(None)
}

pub(super) async fn write(db: &sqlx::SqlitePool, rows: &[Row], folder: &Path) -> Result<bool> {
    let Some(art) = source(db, rows).await? else {
        return Ok(false);
    };
    for (name, size) in NAMES.into_iter().zip([1000, 128]) {
        let filter = format!(
            "scale={size}:{size}:force_original_aspect_ratio=decrease:flags=lanczos,pad={size}:{size}:(ow-iw)/2:(oh-ih)/2"
        );
        let pixels = colors::frame(db, art.clone(), &filter, "rgb24").await?;
        encode(&folder.join(name), &pixels, size, size).await?;
    }
    Ok(true)
}

// PPM carries only RGB pixels. Never preserve JPEG reconstruction data or EXIF.
pub(super) async fn encode(path: &Path, pixels: &[u8], width: usize, height: usize) -> Result<()> {
    ensure!(
        pixels.len() == width * height * 3,
        "Неверный размер изображения"
    );
    compress(
        path,
        format!("P6\n{width} {height}\n255\n").as_bytes(),
        pixels,
        if width == 1000 { "2" } else { "1.5" },
    )
    .await
}

pub(super) async fn compress(
    path: &Path,
    header: &[u8],
    pixels: &[u8],
    distance: &str,
) -> Result<()> {
    // Debian 12 ships cjxl 0.7, which requires a seekable input file.
    let dir = tempfile::tempdir()?;
    let source = dir.path().join(if header.is_empty() {
        "image.pam"
    } else {
        "image.ppm"
    });
    let mut input = fs::File::create(&source).await?;
    input.write_all(header).await?;
    input.write_all(pixels).await?;
    input.flush().await?;
    drop(input);
    let status = Command::new("cjxl")
        .kill_on_drop(true)
        .arg(source)
        .arg(path)
        .args([
            "--quiet",
            "--num_threads=1",
            "--container=0",
            "-d",
            distance,
            "-e",
            "7",
        ])
        .status()
        .await
        .context("Не удалось запустить cjxl")?;
    ensure!(status.success(), "Не удалось создать JPEG XL");
    Ok(())
}

pub(super) async fn clear(folder: &Path) -> Result<()> {
    for name in NAMES.into_iter().chain(LEGACY) {
        match fs::remove_file(folder.join(name)).await {
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            result => result?,
        }
    }
    Ok(())
}

// The old hash has already been checked. Keep every audio pin and its file index.
pub(super) async fn upgrade(
    db: &sqlx::SqlitePool,
    rows: &[Row],
    album: &mut Album,
    owner: &Client,
    mut options: Profiles,
) -> Result<Option<String>> {
    let folder = album.dir.path.join("album");
    if album.artwork || album.variants.iter().map(Vec::len).sum::<usize>() + NAMES.len() > 256 {
        return Ok(None);
    }
    let old = album.hash()?;
    if !timeout(Duration::from_secs(30), write(db, rows, &folder)).await?? {
        return Ok(None);
    }
    album.torrent.remove().await?;
    album.torrent = options.seed(owner, folder).await?;
    let hash = album.hash()?;
    for v in album.variants.iter_mut().flatten() {
        v.hash.clone_from(&hash);
    }
    options.artwork = true;
    if let Err(e) = store_seed(db, &members(rows), album, options, Some(&old)).await {
        album.torrent.remove().await?;
        for v in album.variants.iter_mut().flatten() {
            v.hash.clone_from(&old);
        }
        return Err(e);
    }
    album.artwork = true;
    Ok(Some(hash))
}

#[cfg(test)]
#[tokio::test]
async fn approved_artwork_and_legacy_restore() -> Result<()> {
    let tmp = tempfile::tempdir()?;
    let root = tmp.path().canonicalize()?;
    let db = sqlx::SqlitePool::connect("sqlite::memory:").await?;
    catalog::init(&db).await?;
    let owner = client(&root, false, false, 0).await?;
    let source = root.join("track.flac");
    fs::write(&source, vec![7; 16000]).await?;
    let rows = vec![(
        "song".into(),
        source.display().to_string(),
        catalog::file_stamp(&source.metadata()?)?,
        "{}".into(),
    )];
    let legacy: Profiles =
        serde_json::from_str(r#"{"compact":null,"standard":false,"original":true}"#)?;
    assert!(!legacy.artwork);
    assert!(!legacy.small_pieces);
    let artwork = Profiles {
        artwork: true,
        ..legacy
    };
    let cache = root.join("cache");
    let plain = publish_at(
        (&root, &cache),
        &rows,
        &owner,
        artwork,
        None,
        Some(&db),
        None,
    )
    .await?;
    assert_eq!(plain.torrent.info()?.files.len(), 1);
    assert_eq!(plain.torrent.info()?.piece_size, 256 << 10);
    let old = plain.hash()?;
    let peers = vec![SocketAddr::from((
        [127, 0, 0, 1],
        owner.local_addr().port(),
    ))];
    assert!(
        timeout(
            Duration::from_secs(8),
            fetch_picture(
                &plain.hash()?,
                Some(&plain.variants[0][0]),
                false,
                false,
                peers.clone()
            )
        )
        .await??
        .is_none()
    );
    assert_eq!(plain.torrent.status()?.uploaded_bytes, 0);
    plain.torrent.remove().await?;
    plain.release().await?;

    let cover = root.join("cover.png");
    assert!(
        std::process::Command::new("ffmpeg")
            .args([
                "-v",
                "error",
                "-f",
                "lavfi",
                "-i",
                "color=blue:s=360x200",
                "-frames:v",
                "1"
            ])
            .arg(&cover)
            .status()?
            .success()
    );
    let mut album = publish(&root, &rows, &owner, legacy, Some(&old)).await?;
    assert_eq!(old, album.hash()?);
    store_seed(&db, &members(&rows), &album, legacy, None).await?;
    sqlx::query("UPDATE album_seeds SET ready=0")
        .execute(&db)
        .await?;
    let audio = album.dir.path.join("album/0000.flac");
    let before = audio.metadata()?.modified()?;
    sqlx::query("CREATE TRIGGER reject_replace BEFORE INSERT ON album_seeds BEGIN SELECT RAISE(ABORT,'test'); END").execute(&db).await?;
    assert!(
        upgrade(&db, &rows, &mut album, &owner, legacy)
            .await
            .is_err()
    );
    let raw = serde_json::to_string(&members(&rows))?;
    assert!(recovery::pending_approval(&db, &old, &raw).await?);
    assert_eq!(album.variants[0][0].hash, old);
    let folder = album.dir.path.join("album");
    clear(&folder).await?;
    album.torrent = owner
        .seed_with(folder, Version::V2, discovery::trackers())
        .await?;
    assert_eq!(album.hash()?, old);
    sqlx::query("DROP TRIGGER reject_replace")
        .execute(&db)
        .await?;
    let new = upgrade(&db, &rows, &mut album, &owner, legacy)
        .await?
        .unwrap();
    assert_eq!(audio.metadata()?.modified()?, before);
    assert_eq!(new, album.hash()?);
    let active: Vec<String> = sqlx::query_scalar("SELECT hash FROM album_seeds WHERE ready=1")
        .fetch_all(&db)
        .await?;
    assert_eq!(active, std::slice::from_ref(&new));
    let envelopes: Vec<(String, Vec<u8>)> =
        sqlx::query_as("SELECT hash,metainfo FROM album_metainfo")
            .fetch_all(&db)
            .await?;
    assert_eq!(envelopes, [(new.clone(), album.torrent.metainfo()?)]);
    assert_eq!(album.variants[0][0].hash, new);
    assert_eq!(album.variants[0][0].index, 0);
    let files = album.torrent.info()?.files;
    assert_eq!(files.len(), 3);
    assert!(files[0].path.ends_with("0000.flac"));
    let image = timeout(
        Duration::from_secs(8),
        fetch_picture(
            &album.hash()?,
            Some(&album.variants[0][0]),
            false,
            false,
            peers.clone(),
        ),
    )
    .await??
    .context("no remote thumbnail")?;
    assert_eq!(
        image,
        fs::read(album.dir.path.join("album/thumb.jxl")).await?
    );
    assert_eq!(album.torrent.status()?.uploaded_bytes as usize, image.len());
    let large = timeout(
        Duration::from_secs(8),
        fetch_picture(
            &album.hash()?,
            Some(&album.variants[0][0]),
            true,
            false,
            peers,
        ),
    )
    .await??
    .context("no remote cover")?;
    assert_eq!(
        large,
        fs::read(album.dir.path.join("album/cover.jxl")).await?
    );
    let remote_cover = Image::new(large);
    let card = remote_cover.card().await?;
    assert!(std::ptr::eq(card, remote_cover.card().await?));
    let preview = decode(&card.data, 640 * 640).await?;
    assert_eq!(&preview[16..24], &640u32.to_be_bytes().repeat(2));
    let picture = Image::new(image.clone());
    assert_eq!(picture.card().await?.data, image);
    let png = picture.response(&axum::http::HeaderMap::new()).await?;
    assert_eq!(png.headers()["content-type"], "image/png");
    let mut headers = axum::http::HeaderMap::new();
    headers.insert("accept", "image/avif,image/jxl,*/*".parse()?);
    let response = picture.response(&headers).await?;
    assert_eq!(response.headers()["content-type"], "image/jxl");
    assert_eq!(
        axum::body::to_bytes(response.into_body(), 512 << 10).await?,
        image
    );
    for (i, (name, size)) in NAMES.into_iter().zip([1000, 128]).enumerate() {
        assert!(files[i + 1].path.ends_with(name));
        let out = std::process::Command::new("ffprobe")
            .args([
                "-v",
                "error",
                "-show_entries",
                "stream=codec_name,width,height",
                "-of",
                "csv=p=0",
            ])
            .arg(album.dir.path.join("album").join(name))
            .output()?;
        assert_eq!(
            String::from_utf8(out.stdout)?.trim(),
            format!("jpegxl,{size},{size}")
        );
    }
    let hash = album.hash()?;
    assert_ne!(hash, old);
    album.torrent.remove().await?;
    album.dir.keep = true;
    drop(album);
    fs::remove_file(cover).await?;
    let restored = publish(&root, &rows, &owner, artwork, Some(&hash)).await?;
    assert_eq!(restored.hash()?, hash);
    restored.torrent.remove().await?;
    restored.release().await?;
    owner.close().await;
    Ok(())
}

#[cfg(test)]
#[tokio::test]
async fn embedded_and_release_art() -> Result<()> {
    let tmp = tempfile::tempdir()?;
    let root = tmp.path().canonicalize()?;
    let db = sqlx::SqlitePool::connect("sqlite::memory:").await?;
    catalog::init(&db).await?;
    let image = root.join("fixture.jpeg");
    let audio = root.join("track.flac");
    assert!(
        std::process::Command::new("ffmpeg")
            .args([
                "-v",
                "error",
                "-f",
                "lavfi",
                "-i",
                "color=red:s=64x64",
                "-frames:v",
                "1"
            ])
            .arg(&image)
            .status()?
            .success()
    );
    assert!(
        std::process::Command::new("ffmpeg")
            .args(["-v", "error", "-f", "lavfi", "-i", "anullsrc=d=0.1", "-i"])
            .arg(&image)
            .args(["-c:v", "copy", "-disposition:v", "attached_pic"])
            .arg(&audio)
            .status()?
            .success()
    );
    let mut rows = vec![(
        "song".into(),
        audio.display().to_string(),
        String::new(),
        r#"{"cover":true}"#.into(),
    )];
    assert!(write(&db, &rows, &root).await?);
    let embedded = fs::read(root.join(NAMES[0])).await?;
    for name in NAMES {
        fs::remove_file(root.join(name)).await?;
    }
    sqlx::query("INSERT INTO release_art VALUES('edition',?,0)")
        .bind(fs::read(image).await?)
        .execute(&db)
        .await?;
    rows[0].3 = r#"{"release":"edition"}"#.into();
    assert!(write(&db, &rows, &root).await?);
    assert_eq!(fs::read(root.join(NAMES[0])).await?, embedded);
    Ok(())
}
