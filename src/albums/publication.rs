use super::*;

use std::sync::atomic::{AtomicBool, Ordering};

static PUBLISH_WAKE: LazyLock<Notify> = LazyLock::new(Notify::new);
static PUBLISH_MANUAL: AtomicBool = AtomicBool::new(false);
static PUBLISH_ACTIVE: AtomicBool = AtomicBool::new(false);

async fn shared_ids(db: &sqlx::SqlitePool) -> Result<HashSet<String>> {
    Ok(sqlx::query_scalar::<_, Option<String>>(
        "SELECT json_extract(value,'$[0]') FROM album_seeds,json_each(album_seeds.members)",
    )
    .fetch_all(db)
    .await?
    .into_iter()
    .flatten()
    .collect())
}

fn publishable(group: &[Row], shared: &HashSet<String>, c: &Config, roots: &[PathBuf]) -> bool {
    !group.is_empty()
        && group.len() <= 256
        && !group.iter().any(|r| shared.contains(&r.0))
        && group.iter().all(|r| {
            let path = Path::new(&r.1);
            let ext = path
                .extension()
                .and_then(|e| e.to_str())
                .unwrap_or_default()
                .to_lowercase();
            FORMATS.contains(&ext.as_str())
                && (c.source == "mac" || roots.iter().any(|root| path.starts_with(root)))
        })
}

async fn pending_albums(s: &App, c: &Config) -> Result<Vec<Vec<Row>>> {
    let mut shared = shared_ids(&s.db).await?;
    for (file, leader) in sqlx::query_as::<_, (String, String)>(
        "SELECT file_id,leader FROM copy_links WHERE file_id<>leader",
    )
    .fetch_all(&s.db)
    .await?
    {
        if shared.contains(&file) {
            shared.insert(leader);
        }
    }
    let roots = publication_roots(s).await?;
    Ok(all_groups(&s.db, true)
        .await?
        .into_iter()
        .filter(|g| publishable(g, &shared, c, &roots))
        .collect())
}

async fn album_state(s: &App, c: Option<&Config>) -> Result<Value> {
    let mut shares = HashMap::new();
    for (hash, raw, ready) in
        sqlx::query_as::<_, (String, String, bool)>("SELECT hash,members,ready FROM album_seeds")
            .fetch_all(&s.db)
            .await?
    {
        for (id, _) in serde_json::from_str::<Vec<Member>>(&raw)? {
            shares.insert(id, json!({"hash":hash,"ready":ready}));
        }
    }
    let Some(c) = c else {
        return Ok(
            json!({"enabled":false,"shares":shares,"pending":0,"publishing":false,
            "settings":{"auto":false,"profiles":default_profiles()}}),
        );
    };
    let (auto, profiles) = profile_settings(&s.db).await?;
    let pending = pending_albums(s, c).await?.len();
    Ok(json!({
        "enabled":true,
        "shares":shares,
        "pending":pending,
        "publishing":PUBLISH_ACTIVE.load(Ordering::SeqCst),
        "settings":{"auto":auto,"profiles":profiles}
    }))
}

#[cfg(all(test, unix))]
pub(crate) async fn check_import_pin(s: &App) -> Result<()> {
    use std::os::unix::fs::MetadataExt;
    let c = Config {
        source: "nas".into(),
        peer: "mac",
        socket: PathBuf::new(),
    };
    let groups = pending_albums(s, &c).await?;
    assert_eq!(groups.len(), 1);
    let source = Path::new(&groups[0][0].1);
    let mut seeds = Seeds {
        client: tokio::sync::OnceCell::new_with(Some(client(&s.work, false, false, 0).await?)),
        ..Default::default()
    };
    for unified in [false, true] {
        let profiles = Profiles {
            small_pieces: false,
            artwork: false,
            original: true,
            standard: true,
            compact: (!unified).then_some(96),
            unified,
            dual: false,
        };
        let list = members(&groups[0]);
        let raw = serde_json::to_string(&list)?;
        let mut previous = seeds.activate(s, &groups[0], profiles, None).await?;
        let old = previous.hash()?;
        assert_eq!(
            previous
                .dir
                .path
                .join(if unified {
                    "album/0003.flac"
                } else {
                    "album/0002.flac"
                })
                .metadata()?
                .ino(),
            source.metadata()?.ino()
        );
        assert_eq!(source.metadata()?.nlink(), 2);
        let inode = previous.dir.path.join("album/0000.opus").metadata()?.ino();
        store_seed(&s.db, &list, &previous, profiles, None).await?;
        previous.dir.keep = true;
        seeds.active.get_mut().insert(old.clone(), previous);
        recovery::upgrade_opus(s, &c, &seeds, &old, &raw).await?;
        let hash: String = sqlx::query_scalar("SELECT hash FROM album_seeds WHERE ready=1")
            .fetch_one(&s.db)
            .await?;
        assert_ne!(hash, old);
        let album = seeds.active.get_mut().remove(&hash).unwrap();
        assert_eq!(
            album.dir.path.join("album/0000.opus").metadata()?.ino(),
            inode
        );
        assert_eq!(
            album.variants[0].iter().map(|v| v.rate).collect::<Vec<_>>(),
            [160, 64, 0]
        );
        album.torrent.remove().await?;
        drop(album);
        let album = seeds
            .activate(s, &groups[0], profiles.for_publication(), Some(&hash))
            .await?;
        assert_eq!(album.hash()?, hash);
        let pin = album.dir.path.join("album/0002.flac");
        assert_eq!(fs::read(&pin).await?, fs::read(source).await?);
        assert_eq!(source.metadata()?.nlink(), 1);
        assert!(pending_albums(s, &c).await?.is_empty());
        album.torrent.remove().await?;
        album.release().await?;
        assert_eq!(source.metadata()?.nlink(), 1);
        assert!(!pin.exists());
        sqlx::query("DELETE FROM album_seeds WHERE hash=?")
            .bind(&hash)
            .execute(&s.db)
            .await?;
    }
    Ok(())
}

async fn seed_album(
    s: &App,
    c: &Config,
    manager: &Seeds,
    group: &[Row],
    profiles: Profiles,
) -> Result<String> {
    let mut profiles = profiles.for_publication();
    let list = members(group);
    let files = approved(s, c, &list, None).await?;
    let mut album = manager.activate(s, &files, profiles, None).await?;
    let hash = album.hash()?;
    profiles.artwork = album.artwork;
    if let Err(e) = store_seed(&s.db, &list, &album, profiles, None).await {
        album.torrent.remove().await?;
        album.release().await?;
        return Err(e);
    }
    album.dir.keep = true;
    manager.active.lock().await.insert(hash.clone(), album);
    Ok(hash)
}

// Keep the complete BEP 52 envelope (including piece layers) atomic with approval.
pub async fn shares(State(s): State<App>) -> crate::Result<Json<Value>> {
    let c = Config::load();
    Ok(Json(album_state(&s, c.as_ref()).await?))
}

#[derive(serde::Deserialize)]
pub struct PublishSettings {
    auto: bool,
    profiles: Profiles,
}
pub async fn configure(
    State(s): State<App>,
    Json(data): Json<PublishSettings>,
) -> crate::Result<Response> {
    let Some(c) = Config::load() else {
        return Ok(StatusCode::NOT_FOUND.into_response());
    };
    let profiles = data.profiles.for_publication();
    let guard = SEEDS.read().await;
    sqlx::query("UPDATE album_settings SET auto=?,profiles=?,revision=revision+1 WHERE id=1")
        .bind(data.auto)
        .bind(serde_json::to_string(&profiles)?)
        .execute(&s.db)
        .await?;
    drop(guard);
    portraits::WAKE.notify_one();
    if data.auto {
        PUBLISH_WAKE.notify_one();
    }
    Ok(Json(album_state(&s, Some(&c)).await?).into_response())
}

pub async fn publish_all(State(s): State<App>) -> crate::Result<Response> {
    let Some(c) = Config::load() else {
        return Ok(StatusCode::NOT_FOUND.into_response());
    };
    PUBLISH_MANUAL.store(true, Ordering::SeqCst);
    PUBLISH_WAKE.notify_one();
    Ok(Json(album_state(&s, Some(&c)).await?).into_response())
}

fn publication_error(error: &anyhow::Error) -> String {
    if let Some(io) = error.downcast_ref::<std::io::Error>() {
        let reason = match io.kind() {
            std::io::ErrorKind::PermissionDenied => "Недостаточно прав для доступа к файлу",
            std::io::ErrorKind::NotFound => "Файл или папка недоступны",
            std::io::ErrorKind::StorageFull => "В хранилище закончилось место",
            _ => "Ошибка доступа к файлу",
        };
        return format!("{reason} ({io})");
    }
    format!("{error:#}")
}

#[cfg(test)]
#[test]
fn publication_error_preserves_cause() {
    let err = anyhow::Error::from(std::io::Error::from_raw_os_error(13))
        .context("opening /data/albums/pins/private/album/0003.flac");
    let message = publication_error(&err);
    assert!(message.contains("прав"));
    assert!(!message.contains("/data"));
}

#[test]
fn publication_respects_withdrawal_between_albums() {
    let allowed = Profiles {
        original: true,
        artwork: true,
        ..default_profiles()
    };
    let restricted = Profiles {
        original: false,
        artwork: false,
        ..allowed
    };
    for manual in [true, false] {
        assert_eq!(allowed.for_next_album(restricted, manual), restricted);
    }
    assert_eq!(restricted.for_next_album(allowed, true), restricted);
}

pub(super) async fn worker(s: App, c: Config) {
    let mut failed: HashMap<String, Instant> = HashMap::new();
    loop {
        let manual = PUBLISH_MANUAL.swap(false, Ordering::SeqCst);
        let (auto, profiles) = match profile_settings(&s.db).await {
            Ok(v) => v,
            Err(e) => {
                eprintln!("public settings: {e:#}");
                (false, default_profiles())
            }
        };
        if manual || auto {
            let groups = match pending_albums(&s, &c).await {
                Ok(g) => g,
                Err(e) => {
                    eprintln!("public albums: {e:#}");
                    Vec::new()
                }
            };
            for group in groups {
                let Ok((enabled, current)) = profile_settings(&s.db).await else {
                    break;
                };
                if !manual && !enabled {
                    break;
                }
                let profiles = profiles.for_next_album(current, manual);
                let key = group[0].0.clone();
                if !manual
                    && failed
                        .get(&key)
                        .is_some_and(|t| t.elapsed() < Duration::from_secs(600))
                {
                    continue;
                }
                PUBLISH_ACTIVE.store(true, Ordering::SeqCst);
                let result = {
                    let manager = SEEDS.read().await;
                    seed_album(&s, &c, &manager, &group, profiles).await
                };
                PUBLISH_ACTIVE.store(false, Ordering::SeqCst);
                match result {
                    Ok(_) => {
                        failed.remove(&key);
                        let _ = sqlx::query(
                            "DELETE FROM operation_errors WHERE task='Публикация' AND item=?",
                        )
                        .bind(&key)
                        .execute(&s.db)
                        .await;
                    }
                    Err(e) => {
                        eprintln!("public album: {e:#}");
                        failed.insert(key.clone(), Instant::now());
                        let _ =
                            operations::issue(&s.db, "Публикация", &key, &publication_error(&e))
                                .await;
                    }
                }
            }
        }
        let delay = if auto {
            Duration::from_secs(30)
        } else {
            Duration::from_secs(300)
        };
        tokio::select! {
            _ = PUBLISH_WAKE.notified() => {}
            _ = tokio::time::sleep(delay) => {}
        }
    }
}

#[derive(serde::Deserialize)]
pub struct Share {
    ids: Vec<String>,
    publish: bool,
    authorized: bool,
    #[serde(default)]
    profiles: Profiles,
}
pub async fn share(State(s): State<App>, Json(data): Json<Share>) -> crate::Result<Response> {
    let Some(c) = Config::load() else {
        return Ok(StatusCode::NOT_FOUND.into_response());
    };
    let Some(id) = data.ids.first() else {
        return Ok(StatusCode::BAD_REQUEST.into_response());
    };
    let mut manager = SEEDS.write().await;
    let prior = sqlx::query_scalar::<_, String>(
        "SELECT hash FROM album_seeds,json_each(members) WHERE json_extract(value,'$[0]')=?",
    )
    .bind(id)
    .fetch_optional(&s.db)
    .await?;
    if !data.publish {
        if let Some(hash) = prior {
            if let Some(album) = manager.active.get_mut().get(&hash) {
                album.torrent.remove().await?;
            }
            let raw =
                sqlx::query_scalar::<_, String>("SELECT members FROM album_seeds WHERE hash=?")
                    .bind(&hash)
                    .fetch_one(&s.db)
                    .await?;
            let profiles =
                sqlx::query_scalar::<_, String>("SELECT options FROM album_profiles WHERE hash=?")
                    .bind(&hash)
                    .fetch_optional(&s.db)
                    .await?
                    .map(|v| serde_json::from_str::<Profiles>(&v))
                    .transpose()?
                    .unwrap_or_default();
            let active = manager.active.get_mut().remove(&hash);
            manager.close_if_idle().await;
            sqlx::query("DELETE FROM album_seeds WHERE hash=?")
                .bind(&hash)
                .execute(&s.db)
                .await?;
            portraits::WAKE.notify_one();
            if let Some(album) = active {
                album.release().await?;
            } else {
                let path = s.work.join("pins").join(profiles.key(&raw));
                if path.try_exists()? {
                    fs::remove_dir_all(path).await?;
                }
            }
            let sentinel = s.data.join("cache").join(".unpin");
            tokio::task::spawn_blocking(move || catalog::trim_cache(&sentinel)).await??;
        }
        return Ok(StatusCode::NO_CONTENT.into_response());
    }
    if !data.authorized {
        return Ok(StatusCode::FORBIDDEN.into_response());
    }
    let group = rows(&s.db, &c.source, &document(&c.source, id)).await?;
    let mut expected = data.ids;
    expected.sort();
    let mut actual = group.iter().map(|r| r.0.clone()).collect::<Vec<_>>();
    actual.sort();
    if prior.is_some() || actual != expected {
        return Ok((
            StatusCode::CONFLICT,
            "Состав альбома изменился. Откройте треклист ещё раз.",
        )
            .into_response());
    }
    let mut profiles = data.profiles.for_publication();
    profiles.small_pieces = profile_settings(&s.db).await?.1.small_pieces;
    let hash = seed_album(&s, &c, &manager, &group, profiles).await?;
    Ok(Json(json!({"hash":hash})).into_response())
}

#[tokio::test]
async fn pending_albums_skip_shared_unsupported_and_foreign_paths() -> Result<()> {
    let db = sqlx::SqlitePool::connect("sqlite::memory:").await?;
    catalog::init(&db).await?;
    let c = Config {
        source: "nas".into(),
        peer: "mac",
        socket: PathBuf::new(),
    };
    let music = Path::new("/music");
    for (id, path, release, album) in [
        ("a", "/music/a.flac", "r1", "A"),
        ("b", "/music/b.flac", "r1", "A"),
        ("c", "/music/c.mp3", "", "B"),
        ("d", "/music/d.wav", "", "C"),
        ("e", "/other/e.flac", "", "D"),
        ("f", "/music/f.flac", "", ""),
    ] {
        let tags = json!({"title":id,"artist":"X","album":album,"release":release});
        sqlx::query("INSERT INTO files(id,path,stamp,tags) VALUES(?,?,?,?)")
            .bind(id)
            .bind(path)
            .bind("stamp")
            .bind(tags.to_string())
            .execute(&db)
            .await?;
    }
    let groups = all_groups(&db, false).await?;
    assert_eq!(groups.len(), 5);
    let shared = HashSet::from(["c".to_string()]);
    let pending: Vec<_> = groups
        .iter()
        .filter(|g| publishable(g, &shared, &c, &[music.to_owned()]))
        .map(|g| g.iter().map(|r| r.0.as_str()).collect::<Vec<_>>())
        .collect();
    assert_eq!(pending, vec![vec!["a", "b"], vec!["f"]]);
    let (auto, profiles) = profile_settings(&db).await?;
    assert!(!auto);
    assert!(profiles.artwork);
    assert_eq!(profiles, default_profiles());
    assert!(profiles.small_pieces);
    sqlx::query("UPDATE album_settings SET profiles=json_remove(profiles,'$.small_pieces')")
        .execute(&db)
        .await?;
    catalog::init(&db).await?;
    assert!(profile_settings(&db).await?.1.small_pieces);
    sqlx::query(
        "UPDATE album_settings SET profiles=json_set(profiles,'$.small_pieces',json('false'))",
    )
    .execute(&db)
    .await?;
    catalog::init(&db).await?;
    assert!(!profile_settings(&db).await?.1.small_pieces);
    Ok(())
}
