use super::*;

pub async fn start(s: &App, restored: tokio::sync::oneshot::Sender<()>) -> Result<()> {
    portraits::restore(s).await?;
    let Some(c) = Config::load() else {
        return Ok(());
    };
    let root = s.data.join("albums");
    fs::create_dir_all(&root).await?;
    let mut old = fs::read_dir(&root).await?;
    while let Some(entry) = old.next_entry().await? {
        let name = entry.file_name();
        let name = name.to_string_lossy();
        if (name.starts_with("seed-") || name.starts_with("get-"))
            && entry.file_type().await?.is_dir()
        {
            fs::remove_dir_all(entry.path()).await?;
        }
    }
    sqlx::query("UPDATE album_seeds SET ready=0")
        .execute(&s.db)
        .await?;
    let db = s.db.clone();
    let approvals = sqlx::query_as::<_, (String, String, String)>(
        "SELECT hash,members,options FROM album_seeds JOIN album_profiles USING(hash)",
    )
    .fetch_all(&db)
    .await?;
    let mut keys = HashSet::new();
    let mut seeds = Vec::new();
    for (hash, raw, options) in approvals {
        keys.insert(serde_json::from_str::<Profiles>(&options)?.key(&raw));
        seeds.push((hash, raw));
    }
    let pins = s.work.join("pins");
    fs::create_dir_all(&pins).await?;
    let mut entries = fs::read_dir(&pins).await?;
    while let Some(entry) = entries.next_entry().await? {
        let hash = entry.file_name().to_string_lossy().into_owned();
        if valid_hash(&hash) && !keys.contains(&hash) && entry.file_type().await?.is_dir() {
            fs::remove_dir_all(entry.path()).await?;
        }
    }
    // Only named, previously approved hashes may be republished with artwork.
    let upgrades: HashSet<String> = fs::read_to_string(s.data.join("artwork-upgrades.txt"))
        .await
        .unwrap_or_default()
        .lines()
        .map(str::to_owned)
        .collect();
    let migrate: HashSet<String> = fs::read_to_string(s.data.join("opus-pair-upgrades.txt"))
        .await
        .unwrap_or_default()
        .lines()
        .map(str::to_owned)
        .collect();
    let (send, mut receive) = tokio::sync::mpsc::unbounded_channel::<(String, String)>();
    let app = s.clone();
    let config = c.clone();
    tokio::spawn(async move {
        while let Some((hash, raw)) = receive.recv().await {
            let manager = SEEDS.read().await;
            if let Err(e) = upgrade_opus(&app, &config, &manager, &hash, &raw).await {
                eprintln!("Opus upgrade {hash}: {e:#}");
            }
        }
    });
    let restore_s = s.clone();
    let worker_config = c.clone();
    tokio::spawn(async move {
        let mut pending = seeds;
        let catalog = Mutex::new(RestoreCatalog::default());
        let mut restored = Some(restored);
        // A newly mounted Synology share may briefly deny opens on hardlinks.
        // Retry only transient NAS I/O, never a changed release or a revoked grant.
        for delay in [0, 5, 20, 60, 120] {
            if pending.is_empty() {
                break;
            }
            if delay > 0 {
                tokio::time::sleep(Duration::from_secs(delay)).await;
            }
            let mut work = std::mem::take(&mut pending).into_iter();
            let restore_one = async |item: Option<(String, String)>| {
                let (hash, raw) = item?;
                // Bind consent to the exact ordered track IDs and source stamps across hash changes.
                let replace = migrate.contains(&pin_key(&raw));
                if let Err(e) = restore(
                    &restore_s,
                    &c,
                    &catalog,
                    &hash,
                    &raw,
                    upgrades.contains(&hash) && !replace,
                )
                .await
                {
                    if delay < 120 && c.source == "nas" && transient_io(&e) {
                        eprintln!("NAS album temporarily inaccessible, retry scheduled");
                        return Some((hash, raw));
                    }
                    eprintln!("paused public album: {e}");
                } else if replace {
                    let _ = send.send((hash, raw));
                }
                None
            };
            while let Some(first) = work.next() {
                let (a, b) = tokio::join!(restore_one(Some(first)), restore_one(work.next()));
                pending.extend(a);
                pending.extend(b);
            }
            if let Some(done) = restored.take() {
                let _ = done.send(());
            }
        }
    });
    tokio::spawn(playback::worker(s.clone()));
    tokio::spawn(publication::worker(s.clone(), worker_config));
    tokio::spawn(portraits::worker(s.clone()));
    Ok(())
}

fn transient_io(error: &anyhow::Error) -> bool {
    use std::io::ErrorKind;
    error.downcast_ref::<std::io::Error>().is_some_and(|e| {
        matches!(
            e.kind(),
            ErrorKind::PermissionDenied
                | ErrorKind::Interrupted
                | ErrorKind::TimedOut
                | ErrorKind::WouldBlock
        )
    })
}

pub(super) async fn pending_approval(db: &sqlx::SqlitePool, hash: &str, raw: &str) -> Result<bool> {
    Ok(sqlx::query_scalar(
        "SELECT EXISTS(SELECT 1 FROM album_seeds WHERE hash=? AND members=? AND ready=0)",
    )
    .bind(hash)
    .bind(raw)
    .fetch_one(db)
    .await?)
}

async fn restore(
    s: &App,
    c: &Config,
    catalog: &Mutex<RestoreCatalog>,
    hash: &str,
    raw: &str,
    upgrade: bool,
) -> Result<()> {
    let manager = SEEDS.read().await;
    if manager.active.lock().await.contains_key(hash) || !pending_approval(&s.db, hash, raw).await?
    {
        return Ok(());
    }
    let files = approved(
        s,
        c,
        &serde_json::from_str::<Vec<Member>>(raw)?,
        Some(catalog),
    )
    .await?;
    let options: Profiles =
        sqlx::query_scalar::<_, String>("SELECT options FROM album_profiles WHERE hash=?")
            .bind(hash)
            .fetch_optional(&s.db)
            .await?
            .map(|v| serde_json::from_str(&v))
            .transpose()?
            .unwrap_or_default();
    let upgrade = upgrade && !options.artwork;
    let folder = s.work.join("pins").join(options.key(raw)).join("album");
    if upgrade {
        // A crash before the transaction committed may have left unreferenced images.
        artwork::clear(&folder).await?;
    }
    let mut album = manager.activate(s, &files, options, Some(hash)).await?;
    if album.hash()? != hash {
        album.torrent.remove().await?;
        anyhow::bail!("changed album")
    }
    album.dir.keep = true;
    if upgrade && profile_settings(&s.db).await?.1.artwork {
        let owner = manager.client.get().context("missing seed client")?;
        match artwork::upgrade(&s.db, &files, &mut album, owner, options).await {
            Ok(Some(new)) => {
                manager.active.lock().await.insert(new, album);
                return Ok(());
            }
            Ok(None) => {}
            Err(e) => {
                eprintln!("album artwork upgrade failed: {e}");
                artwork::clear(&folder).await?;
                album.torrent = options.seed(owner, folder).await?;
                ensure!(album.hash()? == hash, "changed album");
            }
        }
    }
    let mut tx = s.db.begin().await?;
    store_metainfo(&mut tx, hash, &album).await?;
    sqlx::query("UPDATE album_seeds SET ready=1 WHERE hash=?")
        .bind(hash)
        .execute(&mut *tx)
        .await?;
    tx.commit().await?;
    manager.active.lock().await.insert(hash.to_owned(), album);
    Ok(())
}

// Retain the verified old seed until both the replacement and its references are durable.
pub(super) async fn upgrade_opus(
    s: &App,
    c: &Config,
    manager: &Seeds,
    hash: &str,
    raw: &str,
) -> Result<()> {
    let Some(previous) = manager
        .active
        .lock()
        .await
        .get(hash)
        .map(|a| a.variants.clone())
    else {
        return Ok(());
    };
    let options: String = sqlx::query_scalar("SELECT options FROM album_profiles WHERE hash=?")
        .bind(hash)
        .fetch_one(&s.db)
        .await?;
    let old: Profiles = serde_json::from_str(&options)?;
    if old.dual {
        return Ok(());
    }
    let profiles = old.for_publication();
    let list: Vec<Member> = serde_json::from_str(raw)?;
    let rows = approved(s, c, &list, None).await?;
    let owner = manager.client.get().context("missing seed client")?;
    let mut next = publish_at(
        (&s.work.canonicalize()?, &s.data.join("cache")),
        &rows,
        owner,
        profiles,
        None,
        Some(&s.db),
        Some((old, &previous)),
    )
    .await?;
    let new_hash = next.hash()?;
    ensure!(new_hash != hash, "unchanged Opus profiles");
    if let Err(e) = store_seed(&s.db, &list, &next, profiles, Some(hash)).await {
        next.torrent.remove().await?;
        return Err(e);
    }
    next.dir.keep = true;
    for file in &next.encoded {
        file.activate();
    }
    let mut old = {
        let mut active = manager.active.lock().await;
        active.insert(new_hash, next);
        active.remove(hash).context("old seed missing")?
    };
    old.torrent.remove().await?;
    old.dir.keep = false;
    Ok(())
}

#[tokio::test]
async fn nas_retry_requires_transient_io_and_original_pending_approval() -> Result<()> {
    use std::io::{Error, ErrorKind};
    assert!(transient_io(
        &anyhow::Error::from(Error::from(ErrorKind::PermissionDenied)).context("open")
    ));
    assert!(!transient_io(&anyhow::anyhow!("changed album")));
    assert!(!transient_io(&Error::from(ErrorKind::NotFound).into()));
    let db = sqlx::SqlitePool::connect("sqlite::memory:").await?;
    catalog::init(&db).await?;
    sqlx::query("INSERT INTO album_seeds(hash,members,ready) VALUES('h','original',0)")
        .execute(&db)
        .await?;
    assert!(pending_approval(&db, "h", "original").await?);
    assert!(!pending_approval(&db, "h", "different").await?);
    sqlx::query("UPDATE album_seeds SET ready=1")
        .execute(&db)
        .await?;
    assert!(!pending_approval(&db, "h", "original").await?);
    sqlx::query("DELETE FROM album_seeds").execute(&db).await?;
    assert!(!pending_approval(&db, "h", "original").await?);
    Ok(())
}
