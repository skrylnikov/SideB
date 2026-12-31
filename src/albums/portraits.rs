// One immutable v2 directory per approved revision. The Ed25519 public key stays stable.
use super::*;
use axum::{body::Bytes, extract::Query, http::HeaderMap};
use ring::signature::{Ed25519KeyPair, KeyPair};
use serde::{Deserialize, Serialize};
use std::process::Stdio;
use tokio::process::Command;
use ztorrent_rust::{DhtItem, DhtSignature, Torrent};

pub(super) const THUMB: u32 = 640;

#[derive(Default, Serialize, Deserialize)]
struct Profile {
    name: String,
    publisher: String,
    revision: u64,
    photos: Vec<String>,
    #[serde(default, rename = "thumbSize")]
    thumb_size: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    automatic: Option<String>,
    members: Vec<MemberPhoto>,
    banner: bool,
    logo: bool,
}

#[derive(Serialize, Deserialize)]
struct MemberPhoto {
    name: String,
    file: String,
}

impl Profile {
    fn files(&self) -> impl Iterator<Item = &str> {
        self.photos
            .iter()
            .map(String::as_str)
            .chain(self.members.iter().map(|m| m.file.as_str()))
            .chain(self.banner.then_some("banner.jxl"))
            .chain(self.logo.then_some("logo.jxl"))
            .chain((!self.photos.is_empty()).then_some("thumb.jxl"))
    }
}

#[derive(Deserialize, PartialEq)]
#[serde(rename_all = "lowercase")]
enum Kind {
    Photo,
    Banner,
    Logo,
    Member,
    Withdraw,
}

#[derive(Deserialize)]
pub struct Change {
    artist: String,
    previous: Option<String>,
    kind: Kind,
    #[serde(default)]
    member: String,
    #[serde(default)]
    authorized: bool,
}

fn signed(secret: &[u8], torrent: &Torrent, revision: i64) -> Result<DhtItem> {
    let signer =
        Ed25519KeyPair::from_pkcs8(secret).map_err(|_| anyhow::anyhow!("invalid artist key"))?;
    // The old ih2 pointer used seq = revision. Supersede it even on a plain restart.
    let seq = u64::try_from(revision)? + 1;
    let value = torrent.update_value()?;
    let signature = signer.sign(&ztorrent_rust::signing_bytes(&value, &[], seq)?);
    DhtItem::signed(
        value,
        DhtSignature {
            key: signer.public_key().as_ref().try_into()?,
            seq,
            sig: signature.as_ref().try_into()?,
            salt: vec![],
        },
    )
}

static REFRESH: Notify = Notify::const_new();

async fn refresh(db: sqlx::SqlitePool) {
    let mut sent = HashSet::new();
    let mut renew = tokio::time::interval(Duration::from_secs(3600));
    loop {
        tokio::select! {
            _ = REFRESH.notified() => {},
            _ = renew.tick() => sent.clear(),
        }
        let rows = sqlx::query_as::<_, (String, Vec<u8>, i64)>(
            "SELECT hash,secret,manifest->>'revision' FROM artist_seeds WHERE approved AND ready ORDER BY rowid DESC",
        ).fetch_all(&db).await;
        let rows = match rows {
            Ok(rows) => rows,
            Err(e) => {
                eprintln!("artist DHT: {e}");
                continue;
            }
        };
        {
            let manager = SEEDS.read().await;
            sent.retain(|hash| manager.portraits.contains_key(hash));
        }
        for (hash, key, revision) in rows {
            if sent.contains(&hash) {
                continue;
            }
            let manager = SEEDS.read().await;
            if let Some(torrent) = manager.portraits.get(&hash)
                && let Some(client) = manager.client.get()
            {
                let item = match signed(&key, torrent, revision) {
                    Ok(item) => item,
                    Err(e) => {
                        eprintln!("artist update {hash}: {e:#}");
                        continue;
                    }
                };
                if matches!(timeout(Duration::from_secs(8), client.dht_put(&item, None)).await, Ok(Ok(n)) if n>0)
                {
                    sent.insert(hash);
                } else {
                    eprintln!("artist DHT update pending: {hash}");
                }
            }
        }
    }
}

fn base(root: &Path, folder: &str) -> Result<PathBuf> {
    let id = uuid::Uuid::parse_str(folder)?;
    Ok(root.join("portraits").join(id.to_string()))
}

async fn resume(s: &App, manager: &mut Seeds, hash: &str) -> Result<()> {
    let (folder, raw): (String, Vec<u8>) =
        sqlx::query_as("SELECT folder,metainfo FROM artist_seeds WHERE hash=? AND approved")
            .bind(hash)
            .fetch_one(&s.db)
            .await?;
    let root = s.work.canonicalize()?;
    let dir = base(&root, &folder)?;
    ensure!(dir.canonicalize()? == dir, "invalid artist folder");
    let raw = Client::verified_v2_metainfo(&discovery::magnet(hash, true), &raw)?;
    let torrent = manager
        .owner(&root)
        .await?
        .resume_seed(dir, raw, vec![], false)
        .await?;
    manager.portraits.insert(hash.to_owned(), torrent);
    sqlx::query("UPDATE artist_seeds SET ready=1 WHERE hash=?")
        .bind(hash)
        .execute(&s.db)
        .await?;
    REFRESH.notify_one();
    s.mesh.wake.notify_one();
    Ok(())
}

async fn stop(s: &App, manager: &mut Seeds, hash: &str, withdraw: bool) -> Result<()> {
    if let Some(t) = manager.portraits.get(hash) {
        t.remove().await?;
    }
    manager.portraits.remove(hash);
    manager.close_if_idle().await;
    sqlx::query("UPDATE artist_seeds SET approved=approved AND NOT ?,ready=0 WHERE hash=?")
        .bind(withdraw)
        .bind(hash)
        .execute(&s.db)
        .await?;
    s.mesh.wake.notify_one();
    Ok(())
}

pub(super) async fn restore(s: &App) -> Result<()> {
    sqlx::query("UPDATE artist_seeds SET ready=0 WHERE ready")
        .execute(&s.db)
        .await?;
    let manual = sqlx::query_scalar::<_, String>(
        "SELECT hash FROM artist_seeds WHERE approved AND manifest->>'automatic' IS NULL",
    )
    .fetch_all(&s.db)
    .await?;
    for hash in manual {
        if let Err(e) = resume(s, &mut *SEEDS.write().await, &hash).await {
            eprintln!("artist seed {hash}: {e:#}");
        }
    }
    tokio::spawn(refresh(s.db.clone()));
    Ok(())
}

pub(super) static WAKE: Notify = Notify::const_new();

pub(super) async fn worker(s: App) {
    let mut last = None;
    loop {
        if let Err(e) = sync(&s, &SEEDS, &mut last).await {
            eprintln!("automatic artist photos: {e:#}");
        }
        tokio::select! {
            _ = WAKE.notified() => {},
            _ = tokio::time::sleep(Duration::from_secs(30)) => {},
        }
    }
}

async fn sync(
    s: &App,
    seeds: &tokio::sync::RwLock<Seeds>,
    last: &mut Option<(bool, i64, i64)>,
) -> Result<()> {
    let mut tx = s.db.begin().await?;
    let version: (bool, i64, i64) = sqlx::query_as(
        "SELECT auto,version,coalesce((SELECT max(id) FROM artist_profiles WHERE photo IS NOT NULL),0)
         FROM album_settings,catalog_state",
    )
    .fetch_one(&mut *tx)
    .await?;
    if *last == Some(version) {
        return Ok(());
    }
    let mut eligible = HashMap::new();
    if version.0 {
        let albums: HashMap<String, String> = sqlx::query_as(
            "SELECT f.id,a.hash FROM album_seeds a,json_each(a.members) m
             JOIN files f ON f.id=m.value->>0 AND f.stamp=m.value->>1 WHERE a.ready",
        )
        .fetch_all(&mut *tx)
        .await?
        .into_iter()
        .collect();
        if !albums.is_empty() {
            let mut tracks = crate::artists::collection(&mut tx).await?;
            let mut sources = HashMap::new();
            // Match SiftMesh's single public credit. Never publish a private roster.
            tracks.retain(|track| {
                if let Some([a]) = track["artists"].as_array().map(Vec::as_slice)
                    && a["name"] == track["artist"]
                    && let Some(key) = a["key"].as_str()
                    && let Some(hash) = albums.get(track["id"].as_str().unwrap_or_default())
                {
                    sources.insert(key.to_owned(), hash);
                    return true;
                }
                false
            });
            for (artist, name) in profiles::candidates(&tracks) {
                eligible.insert(artist.clone(), (name, sources[&artist].clone()));
            }
        }
    }
    let rows = sqlx::query_as::<_, (String, Option<String>, bool, bool)>(
        "SELECT coalesce(s.artist,p.artist),s.hash,coalesce(s.ready,0),
                s.manifest->>'automatic' IS p.profile->>'photoHash'
         FROM artist_profiles p FULL JOIN artist_seeds s USING(artist)
         WHERE (s.approved AND s.manifest->>'automatic' IS NOT NULL)
            OR (s.hash IS NULL AND p.photo IS NOT NULL AND p.profile->>'thumbSize'=?)",
    )
    .bind(THUMB)
    .fetch_all(&mut *tx)
    .await?;
    tx.commit().await?;
    let mut failed = false;
    for (artist, previous, ready, unchanged) in rows {
        let credit = eligible.remove(&artist);
        if (credit.is_none() && !ready) || (credit.is_some() && ready && unchanged) {
            continue;
        }
        let mut manager = seeds.write().await;
        if profile_settings(&s.db).await?.0 != version.0 {
            return Ok(());
        }
        let result = async {
            let Some((name, album)) = credit else {
                return stop(s, &mut manager, previous.as_ref().unwrap(), false).await;
            };
            // Recheck both grants under the same lock as manual withdrawals.
            let active = sqlx::query_scalar::<_, bool>(
                "SELECT ready FROM album_seeds WHERE hash=?"
            ).bind(album).fetch_optional(&s.db).await?;
            if active != Some(true) {
                return Ok(());
            }
            if let Some(hash) = &previous && unchanged {
                return resume(s, &mut manager, hash).await;
            }
            let cached = sqlx::query_as::<_, (Vec<u8>, Vec<u8>)>(
                "SELECT p.photo,p.thumb FROM artist_profiles p LEFT JOIN artist_seeds s USING(artist)
                 WHERE p.artist=? AND s.hash IS ? AND (s.hash IS NULL OR s.approved)"
            )
            .bind(&artist)
            .bind(&previous)
            .fetch_optional(&s.db)
            .await?;
            let Some((photo, thumb)) = cached else { return Ok(()) };
            let change = Change {
                artist,
                previous,
                kind: Kind::Photo,
                member: String::new(),
                authorized: true,
            };
            let response = update(s, change, photo.into(), &mut manager, Some(Cached { name, thumb })).await?;
            ensure!(response.status().is_success(), "artist update: {}", response.status());
            Ok(())
        }.await;
        if let Err(e) = result {
            failed = true;
            eprintln!("artist auto publish: {e:#}");
        }
    }
    if !failed {
        *last = Some(version);
    }
    Ok(())
}

pub(super) async fn render(data: &[u8], file: &Path, logo: bool, thumb: bool) -> Result<Vec<u8>> {
    let (codec, max_pixels) = if thumb && data.starts_with(b"P7") {
        // The thumbnail uses the resized, uncompressed frame from the first pass.
        ("pam", "2560000")
    } else if data.starts_with(b"\xff\xd8\xff") {
        ("mjpeg", "50000000")
    } else if data.starts_with(b"\x89PNG\r\n\x1a\n") {
        ("png", "32000000")
    } else {
        anyhow::bail!("expected JPEG or PNG")
    };
    let filter = if thumb {
        &format!("crop=min(iw\\,ih):min(iw\\,ih),scale={THUMB}:{THUMB}:flags=lanczos")
    } else {
        "scale=w='min(iw,1600)':h='min(ih,1600)':force_original_aspect_ratio=decrease:flags=lanczos"
    };
    let mut child = Command::new("ffmpeg")
        .kill_on_drop(true)
        .args([
            "-nostdin",
            "-v",
            "error",
            "-threads",
            "1",
            "-protocol_whitelist",
            "pipe",
            "-f",
            "image2pipe",
            "-c:v",
            codec,
            "-max_pixels",
            max_pixels,
            "-i",
            "pipe:0",
            "-frames:v",
            "1",
            "-vf",
            filter,
            "-pix_fmt",
            if logo { "rgba" } else { "rgb24" },
            "-c:v",
            "pam",
            "-f",
            "image2pipe",
            "pipe:1",
        ])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()?;
    let mut input = child.stdin.take().unwrap();
    let (_, out) = tokio::try_join!(
        async move { input.write_all(data).await },
        child.wait_with_output()
    )?;
    ensure!(
        out.status.success() && out.stdout.starts_with(b"P7"),
        "invalid photo"
    );
    artwork::compress(file, b"", &out.stdout, if logo { "0" } else { "1.5" }).await?;
    ensure!(
        file.metadata()?.len() <= if thumb { 512 << 10 } else { 10 << 20 },
        "photo too large"
    );
    Ok(out.stdout)
}

struct Cached {
    name: String,
    thumb: Vec<u8>,
}

async fn prepare(
    profile: &mut Profile,
    change: &Change,
    data: &[u8],
    cached: Option<Cached>,
    old: Option<&Path>,
    folder: &Path,
) -> Result<()> {
    fs::create_dir_all(folder).await?;
    let file = match change.kind {
        Kind::Photo | Kind::Member => format!("{:04}.jxl", profile.revision),
        Kind::Banner => "banner.jxl".to_owned(),
        Kind::Logo => "logo.jxl".to_owned(),
        Kind::Withdraw => unreachable!(),
    };
    if let Some(old) = old {
        for name in profile.files() {
            if name == file || (change.kind == Kind::Photo && name == "thumb.jxl") {
                continue;
            }
            let source = old.join(name);
            ensure!(
                source.canonicalize()? == source && source.is_file(),
                "invalid prior photo"
            );
            fs::hard_link(source, folder.join(name)).await?;
        }
    }
    // Only the server's normalized cache can bypass the upload decoder.
    if let Some(cached) = cached {
        profile.automatic = Some(hex::encode(Sha256::digest(data)));
        fs::write(folder.join(&file), data).await?;
        fs::write(folder.join("thumb.jxl"), cached.thumb).await?;
    } else {
        profile.automatic = None;
        let png;
        let data = if data.starts_with(&[255, 10]) || data.starts_with(b"\0\0\0\x0cJXL \r\n\x87\n")
        {
            png = artwork::decode(data, 32_000_000).await?;
            &png[..]
        } else {
            data
        };
        let frame = render(data, &folder.join(&file), change.kind == Kind::Logo, false).await?;
        if change.kind == Kind::Photo {
            render(&frame, &folder.join("thumb.jxl"), false, true).await?;
        }
    }
    match change.kind {
        Kind::Photo => {
            profile.thumb_size = THUMB;
            profile.photos.push(file);
        }
        Kind::Member => profile.members.push(MemberPhoto {
            name: change.member.trim().to_owned(),
            file,
        }),
        Kind::Banner => profile.banner = true,
        Kind::Logo => profile.logo = true,
        Kind::Withdraw => unreachable!(),
    }
    fs::write(folder.join("artist.json"), serde_json::to_vec(profile)?).await?;
    Ok(())
}

pub async fn change(
    State(s): State<App>,
    Query(c): Query<Change>,
    data: Bytes,
) -> crate::Result<Response> {
    if c.kind != Kind::Withdraw && !c.authorized {
        return Ok(StatusCode::FORBIDDEN.into_response());
    }
    if c.kind == Kind::Member
        && (c.member.trim().is_empty()
            || c.member.len() > 256
            || c.member.chars().any(char::is_control))
    {
        return Ok(StatusCode::BAD_REQUEST.into_response());
    }
    // A disconnected upload must not cancel the handover between two running seeds.
    Ok(
        tokio::spawn(async move { update(&s, c, data, &mut *SEEDS.write().await, None).await })
            .await??,
    )
}

async fn update(
    s: &App,
    c: Change,
    data: Bytes,
    manager: &mut Seeds,
    cached: Option<Cached>,
) -> Result<Response> {
    let old = sqlx::query_as::<_, (String, String, String, Vec<u8>)>(
        "SELECT hash,folder,manifest,secret FROM artist_seeds WHERE artist=?",
    )
    .bind(&c.artist)
    .fetch_optional(&s.db)
    .await?;
    if old.as_ref().map(|o| &o.0) != c.previous.as_ref() {
        return Ok((
            StatusCode::CONFLICT,
            "Галерея изменилась. Обновите страницу.",
        )
            .into_response());
    }
    if c.kind == Kind::Withdraw {
        if let Some((hash, ..)) = old {
            stop(s, manager, &hash, true).await?;
        }
        return Ok(StatusCode::NO_CONTENT.into_response());
    }
    let name = if let Some(cached) = &cached {
        cached.name.clone()
    } else {
        let tracks = crate::artists::collection(&mut *s.db.acquire().await?).await?;
        let Some(name) = tracks
            .iter()
            .filter_map(|t| t["artists"].as_array())
            .flatten()
            .find(|a| a["key"] == c.artist)
            .and_then(|a| a["name"].as_str())
        else {
            return Ok(StatusCode::NOT_FOUND.into_response());
        };
        name.to_owned()
    };
    fs::create_dir_all(s.work.join("portraits")).await?;
    let root = s.work.canonicalize()?;
    let (mut profile, secret, prior) = if let Some((_, folder, raw, key)) = old {
        (
            serde_json::from_str::<Profile>(&raw)?,
            key,
            Some(base(&root, &folder)?),
        )
    } else {
        if c.kind != Kind::Photo {
            return Ok(
                (StatusCode::BAD_REQUEST, "Сначала добавьте фото исполнителя").into_response(),
            );
        }
        let key = Ed25519KeyPair::generate_pkcs8(&ring::rand::SystemRandom::new())
            .map_err(|_| anyhow::anyhow!("artist key generation"))?;
        let pair =
            Ed25519KeyPair::from_pkcs8(key.as_ref()).map_err(|_| anyhow::anyhow!("artist key"))?;
        (
            Profile {
                publisher: hex::encode(pair.public_key()),
                ..Default::default()
            },
            key.as_ref().to_vec(),
            None,
        )
    };
    if profile.files().count() >= 254 {
        return Ok(StatusCode::PAYLOAD_TOO_LARGE.into_response());
    }
    profile.name = name;
    profile.revision += 1;
    let id = uuid::Uuid::new_v4().to_string();
    let path = base(&root, &id)?;
    fs::create_dir(&path).await?;
    let mut dir = SeedDir { path, keep: false };
    ensure!(
        dir.path.canonicalize()? == dir.path,
        "invalid artist directory"
    );
    let folder = dir.path.join("artist");
    if let Err(error) = timeout(
        Duration::from_secs(35),
        prepare(
            &mut profile,
            &c,
            &data,
            cached,
            prior.as_ref().map(|p| p.join("artist")).as_deref(),
            &folder,
        ),
    )
    .await?
    {
        eprintln!("artist photo: {error:#}");
        return Ok((
            StatusCode::UNPROCESSABLE_ENTITY,
            "Не удалось обработать фото. Лимит файла — 10 МиБ. JPEG до 50 Мп, JPEG XL и PNG до 32 Мп.",
        )
            .into_response());
    }
    let torrent = manager
        .owner(&root)
        .await?
        .seed_with_piece_length(folder, Version::V2, discovery::trackers(), 32 << 10)
        .await?;
    let save = async {
        let hash = torrent_hash(&torrent)?;
        let raw = torrent.metainfo()?;
        ensure!(raw.len() <= 512 << 10, "gallery manifest too large");
        sqlx::query("INSERT INTO artist_seeds(artist,hash,folder,manifest,secret,metainfo,approved,ready) VALUES(?,?,?,?,?,?,1,1)
        ON CONFLICT(artist) DO UPDATE SET hash=excluded.hash,folder=excluded.folder,manifest=excluded.manifest,metainfo=excluded.metainfo,approved=1,ready=1")
            .bind(&c.artist).bind(&hash).bind(&id).bind(serde_json::to_string(&profile)?).bind(secret).bind(raw).execute(&s.db).await?;
        Ok::<_, anyhow::Error>(hash)
    };
    let hash = match save.await {
        Ok(hash) => hash,
        Err(e) => {
            torrent.remove().await?;
            return Err(e);
        }
    };
    dir.keep = true;
    manager.portraits.insert(hash.clone(), torrent);
    s.mesh.wake.notify_one();
    REFRESH.notify_one();
    if let Some(old) = c.previous {
        if let Some(t) = manager.portraits.get(&old) {
            t.remove().await?;
        }
        manager.portraits.remove(&old);
        if let Some(path) = prior {
            fs::remove_dir_all(path).await?;
        }
    }
    Ok(Json(json!({"hash":hash,"profile":profile})).into_response())
}

static REMOTE: LazyLock<Mutex<HashMap<String, (String, Instant)>>> =
    LazyLock::new(Default::default);

pub(crate) async fn register(hit: &Value) -> Option<String> {
    let hash = hit["appearance"]["portrait"]
        .as_str()
        .filter(|h| valid_hash(h))?;
    let author = hit["author"].as_str()?;
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .ok()?
        .as_millis() as u64;
    let ttl = hit["revision"]
        .as_u64()?
        .checked_add(86400000)?
        .checked_sub(now)?
        .min(3600000);
    let mut active = REMOTE.lock().await;
    active.retain(|_, (_, end)| *end > Instant::now());
    if ttl == 0 || active.len() >= 1024 && !active.contains_key(hash) {
        return None;
    }
    active.insert(
        hash.to_owned(),
        (
            author.to_owned(),
            Instant::now() + Duration::from_millis(ttl),
        ),
    );
    Some(hash.to_owned())
}

pub async fn image(
    State(s): State<App>,
    Param((hash, file)): Param<(String, String)>,
    headers: HeaderMap,
) -> crate::Result<Response> {
    if !valid_hash(&hash) {
        return Ok(StatusCode::NOT_FOUND.into_response());
    }
    let row = sqlx::query_as::<_, (String, String)>(
        "SELECT folder,manifest FROM artist_seeds WHERE hash=?",
    )
    .bind(&hash)
    .fetch_optional(&s.db)
    .await?;
    if let Some((folder, raw)) = row {
        let profile: Profile = serde_json::from_str(&raw)?;
        if profile.files().any(|name| name == file) {
            let path = base(&s.work.canonicalize()?, &folder)?
                .join("artist")
                .join(file);
            ensure_local(&path)?;
            return Ok(artwork::Image::new(fs::read(path).await?.into())
                .response(&headers)
                .await?);
        }
    }
    if file == "thumb.jxl" {
        let source = REMOTE.lock().await.get(&hash).cloned();
        if let Some((author, until)) = source
            && until > Instant::now()
            && community::allowed(&s.db, &author).await?
        {
            return Ok(artwork::remote(&hash, None, 0, &headers).await);
        }
    }
    Ok(StatusCode::NOT_FOUND.into_response())
}

fn ensure_local(path: &Path) -> Result<()> {
    ensure!(
        path.canonicalize()? == path && path.metadata()?.len() <= 10 << 20,
        "invalid local photo"
    );
    Ok(())
}

#[tokio::test]
async fn revision_publishes_last_photo_and_only_selected_credits() -> Result<()> {
    let tmp = tempfile::tempdir()?;
    let s = crate::jobs::test_app(&tmp.path().canonicalize()?, vec![]).await?;
    fs::create_dir_all(&s.work).await?;
    let mut manager = Seeds::default();
    let owner = client(&s.work, false, false, 0).await?;
    let peers = vec![SocketAddr::from((
        [127, 0, 0, 1],
        owner.local_addr().port(),
    ))];
    manager.client.set(owner).ok().unwrap();
    sqlx::query("INSERT INTO files(id,path,stamp,tags) VALUES('private','/private/1','v1',?)")
        .bind(json!({"artist":"Group","album":"Album","title":"Test"}).to_string())
        .execute(&s.db)
        .await?;
    let request = |kind, previous: Option<String>| Change {
        kind,
        previous,
        authorized: true,
        artist: "name:group".into(),
        member: "Voice".into(),
    };
    let mut last = None;
    let mut target = None;
    let mut thumb = vec![];
    for (i, (kind, source, codec)) in [
        (Kind::Photo, "color=red:s=192x160", "png"),
        (Kind::Member, "color=green:s=192x160", "png"),
        (Kind::Logo, "color=blue:s=192x160", "png"),
        (Kind::Banner, "color=yellow:s=192x160", "png"),
        (
            Kind::Photo,
            "color=white:s=7500x5625,format=yuvj420p",
            "mjpeg",
        ),
    ]
    .into_iter()
    .enumerate()
    {
        let input = Command::new("ffmpeg")
            .args([
                "-v",
                "error",
                "-f",
                "lavfi",
                "-i",
                source,
                "-threads",
                "1",
                "-frames:v",
                "1",
                "-c:v",
                codec,
                "-f",
                "image2pipe",
                "pipe:1",
            ])
            .output()
            .await?;
        assert!(input.status.success());
        let reply = update(
            &s,
            request(kind, last.clone()),
            if i == 1 {
                thumb.clone().into()
            } else {
                input.stdout.into()
            },
            &mut manager,
            None,
        )
        .await?;
        assert_eq!(reply.status(), StatusCode::OK);
        let (hash, folder, key, raw): (String, String, Vec<u8>, Vec<u8>) =
            sqlx::query_as("SELECT hash,folder,secret,metainfo FROM artist_seeds")
                .fetch_one(&s.db)
                .await?;
        let revision = (i + 1) as i64;
        let item = signed(&key, &manager.portraits[&hash], revision)?;
        assert_eq!(target.get_or_insert(item.target()), &item.target());
        assert_eq!(item.signature().unwrap().seq, revision as u64 + 1);
        assert_eq!(
            item.value(),
            [b"d2:ih32:".as_slice(), &hex::decode(&hash)?, b"e"].concat()
        );
        assert_ne!(last.as_ref(), Some(&hash));
        assert_eq!(manager.portraits.len(), 1);
        assert_eq!(raw, manager.portraits[&hash].metainfo()?);
        let path = base(&s.work, &folder)?.join("artist");
        let v: Value = serde_json::from_slice(&fs::read(path.join("artist.json")).await?)?;
        assert_eq!(v["revision"], i + 1);
        assert_eq!(v["publisher"], hex::encode(item.signature().unwrap().key));
        let next = fs::read(path.join("thumb.jxl")).await?;
        if i == 0 || i == 4 {
            assert_ne!(thumb, next);
        } else {
            assert_eq!(thumb, next);
        }
        thumb = next;
        if i == 4 {
            assert_eq!(v["photos"], json!(["0001.jxl", "0005.jxl"]));
            assert_eq!(v["members"][0]["name"], "Voice");
            for (file, dimensions) in [
                ("0001.jxl", "192x160"),
                ("0005.jxl", "1600x1200"),
                ("thumb.jxl", "640x640"),
            ] {
                let info = Command::new("jxlinfo")
                    .arg(path.join(file))
                    .output()
                    .await?;
                assert!(info.status.success());
                assert!(String::from_utf8(info.stdout)?.contains(dimensions));
            }
            for file in [
                "0001.jxl",
                "0002.jxl",
                "thumb.jxl",
                "logo.jxl",
                "banner.jxl",
            ] {
                let image = fs::read(path.join(file)).await?;
                assert!(image.starts_with(&[255, 10]));
                artwork::Image::new(image.into())
                    .response(&HeaderMap::new())
                    .await?;
            }
            let stopped = manager.portraits.remove(&hash).unwrap();
            stopped.remove().await?;
            let resumed = manager
                .owner(&s.work)
                .await?
                .resume_seed(base(&s.work, &folder)?, raw, vec![], false)
                .await?;
            let restored = signed(&key, &resumed, revision)?;
            assert_eq!(restored.target(), item.target());
            assert_eq!(
                restored.signature().unwrap().sig,
                item.signature().unwrap().sig
            );
            manager.portraits.insert(hash.clone(), resumed);
            let downloaded = timeout(
                Duration::from_secs(8),
                artwork::fetch_picture(&hash, None, false, false, peers.clone()),
            )
            .await??;
            assert_eq!(downloaded.unwrap(), thumb);
        }
        let snap = mesh::community::snapshot(&s.db, "all").await?;
        assert_eq!(snap["entries"][0]["portrait"], hash);
        assert!(!snap.to_string().contains("Voice"));
        assert_eq!(
            mesh::community::snapshot(&s.db, "selected").await?,
            json!({"entries":[]})
        );
        last = Some(hash);
    }
    assert_eq!(
        update(
            &s,
            request(Kind::Photo, None),
            Bytes::new(),
            &mut manager,
            None
        )
        .await?
        .status(),
        StatusCode::CONFLICT
    );
    update(
        &s,
        request(Kind::Withdraw, last),
        Bytes::new(),
        &mut manager,
        None,
    )
    .await?;
    assert!(manager.portraits.is_empty());
    assert!(
        mesh::community::snapshot(&s.db, "all").await?["entries"][0]
            .get("portrait")
            .is_none()
    );
    assert!(manager.client.get().is_none());
    Ok(())
}

#[tokio::test]
async fn album_switch_controls_only_automatic_galleries() -> Result<()> {
    let tmp = tempfile::tempdir()?;
    let s = crate::jobs::test_app(&tmp.path().canonicalize()?, vec![]).await?;
    fs::create_dir_all(&s.work).await?;
    let seeds = tokio::sync::RwLock::new(Seeds::default());
    let local = || client(&s.work, false, false, 0);
    seeds.write().await.client.set(local().await?).ok().unwrap();
    let mut last = None;
    sqlx::query(
        "INSERT INTO files(id,path,stamp,tags) VALUES('t','track','1','{\"artist\":\"Group\"}')",
    )
    .execute(&s.db)
    .await?;
    let frame = Command::new("ffmpeg")
        .args([
            "-v",
            "error",
            "-f",
            "lavfi",
            "-i",
            "color=blue:s=640x600",
            "-frames:v",
            "1",
            "-c:v",
            "png",
            "-f",
            "image2pipe",
            "pipe:1",
        ])
        .output()
        .await?;
    let file = tmp.path().join("photo.jxl");
    render(&frame.stdout, &file, false, false).await?;
    let photo = fs::read(file).await?;
    sqlx::query(
        "INSERT INTO artist_profiles(artist,profile,photo,thumb,retry_after)
        VALUES('name:group','{\"photo\":true,\"thumbSize\":512}',?,X'00',123)",
    )
    .bind(&photo)
    .execute(&s.db)
    .await?;
    profiles::upgrade_previews(&s.db).await?;
    let (id, thumb): (i64, Vec<u8>) = sqlx::query_as(
        "SELECT id,thumb FROM artist_profiles WHERE retry_after=123 AND profile->>'thumbSize'=640",
    )
    .fetch_one(&s.db)
    .await?;
    assert!(id > 1);
    profiles::upgrade_previews(&s.db).await?;
    assert_eq!(
        sqlx::query_scalar::<_, i64>("SELECT id FROM artist_profiles WHERE artist='name:group'")
            .fetch_one(&s.db)
            .await?,
        id
    );
    let png = artwork::decode(&thumb, THUMB * THUMB).await?;
    assert_eq!(&png[16..24], &THUMB.to_be_bytes().repeat(2));
    sqlx::query("INSERT INTO album_seeds VALUES('a','[[\"t\",\"1\"]]',1)")
        .execute(&s.db)
        .await?;
    sync(&s, &seeds, &mut last).await?;
    assert!(seeds.read().await.portraits.is_empty());
    sqlx::query("UPDATE album_settings SET auto=1")
        .execute(&s.db)
        .await?;
    sqlx::query("UPDATE album_seeds SET ready=0")
        .execute(&s.db)
        .await?;
    sync(&s, &seeds, &mut last).await?;
    assert!(seeds.read().await.portraits.is_empty());
    sqlx::query("UPDATE album_seeds SET ready=1")
        .execute(&s.db)
        .await?;
    sync(&s, &seeds, &mut last).await?;
    let (hash, folder): (String, String) =
        sqlx::query_as("SELECT hash,folder FROM artist_seeds WHERE ready")
            .fetch_one(&s.db)
            .await?;
    let path = base(&s.work, &folder)?.join("artist");
    assert_eq!(fs::read(path.join("0001.jxl")).await?, photo);
    assert_eq!(fs::read(path.join("thumb.jxl")).await?, thumb);
    sync(&s, &seeds, &mut last).await?;
    assert!(seeds.read().await.portraits.contains_key(&hash));
    sqlx::query("UPDATE album_settings SET auto=0")
        .execute(&s.db)
        .await?;
    sync(&s, &seeds, &mut last).await?;
    assert!(seeds.read().await.portraits.is_empty());
    seeds.write().await.client.set(local().await?).ok().unwrap();
    sqlx::query("UPDATE album_settings SET auto=1")
        .execute(&s.db)
        .await?;
    sync(&s, &seeds, &mut last).await?;
    assert!(seeds.read().await.portraits.contains_key(&hash));
    sqlx::query(
        "UPDATE artist_profiles SET id=id+1,photo=thumb,profile=json_set(profile,'$.photoHash',?)",
    )
    .bind(hex::encode(Sha256::digest(&thumb)))
    .execute(&s.db)
    .await?;
    sync(&s, &seeds, &mut last).await?;
    let next: String =
        sqlx::query_scalar("SELECT hash FROM artist_seeds WHERE ready AND manifest->>'revision'=2")
            .fetch_one(&s.db)
            .await?;
    assert_ne!(hash, next);
    stop(&s, &mut *seeds.write().await, &next, true).await?;
    sync(&s, &seeds, &mut last).await?;
    assert!(seeds.read().await.portraits.is_empty());
    Ok(())
}
