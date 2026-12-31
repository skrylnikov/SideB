use super::*;

pub(crate) async fn init(db: &sqlx::SqlitePool) -> Result<()> {
    sqlx::query(
        "CREATE TABLE IF NOT EXISTS album_resume(
        hash TEXT PRIMARY KEY REFERENCES album_seeds(hash) ON DELETE CASCADE,
        snapshot BLOB NOT NULL)",
    )
    .execute(db)
    .await?;
    Ok(())
}

pub(super) async fn save(
    db: &mut sqlx::SqliteConnection,
    hash: &str,
    torrent: &ztorrent_rust::Torrent,
) -> Result<(usize, usize)> {
    let (snapshot, resumed, checked) = torrent.seed_checkpoint()?;
    sqlx::query("INSERT INTO album_resume(hash,snapshot) SELECT hash,? FROM album_seeds WHERE hash=?
        ON CONFLICT(hash) DO UPDATE SET snapshot=excluded.snapshot WHERE snapshot<>excluded.snapshot")
        .bind(snapshot).bind(hash).execute(db).await?;
    Ok((resumed, checked))
}

pub(super) async fn open(
    db: &sqlx::SqlitePool,
    owner: &Client,
    base: &Path,
    hash: &str,
    paused: bool,
) -> Result<Option<ztorrent_rust::Torrent>> {
    ensure!(valid_hash(hash), "invalid seed hash");
    let Some((raw,snapshot)) = sqlx::query_as::<_,(Vec<u8>,Option<Vec<u8>>)>(
        "SELECT metainfo,snapshot FROM album_metainfo LEFT JOIN album_resume USING(hash) WHERE hash=?")
        .bind(hash).fetch_optional(db).await? else { return Ok(None) };
    // Strip display hints and rebuild the tracker list from the local policy.
    let Ok(raw) = Client::verified_v2_metainfo(&discovery::magnet(hash, true), &raw) else {
        return Ok(None);
    };
    Ok(Some(
        owner
            .resume_seed(base.to_owned(), raw, snapshot.unwrap_or_default(), paused)
            .await?,
    ))
}

// Warm existing approvals without interrupting the live publisher. Never announce here.
pub(crate) async fn warm(db: &sqlx::SqlitePool, work: &Path) -> Result<()> {
    init(db).await?;
    let owner = client(work, false, false, 0).await?;
    let rows = sqlx::query_as::<_,(String,String,String)>("SELECT hash,members,options FROM album_seeds JOIN album_profiles USING(hash) WHERE ready=1").fetch_all(db).await?;
    let (mut resumed, mut checked, mut failed) = (0, 0, 0);
    for (n, (hash, members, options)) in rows.iter().enumerate() {
        let base = work
            .join("pins")
            .join(serde_json::from_str::<Profiles>(options)?.key(members));
        let result = async {
            let torrent = open(db, &owner, &base, hash, true)
                .await?
                .context("missing metainfo")?;
            let result = save(&mut *db.acquire().await?, hash, &torrent).await;
            torrent.remove().await?;
            result
        }
        .await;
        match result {
            Ok((r, c)) => {
                resumed += r;
                checked += c;
            }
            Err(e) => {
                failed += 1;
                eprintln!("seed checkpoint {hash}: {e}");
            }
        }
        if n % 10 == 0 || n + 1 == rows.len() {
            eprintln!(
                "albums={}/{} resumed={resumed} checked={checked} failed={failed}",
                n + 1,
                rows.len()
            );
        }
    }
    ensure!(failed == 0, "some seeds could not be verified");
    Ok(())
}

#[tokio::test]
async fn fast_resume_checks_changed_files_and_rejects_bad_data() -> Result<()> {
    let tmp = tempfile::tempdir()?;
    let root = tmp.path().canonicalize()?;
    let db = sqlx::SqlitePool::connect("sqlite::memory:").await?;
    catalog::init(&db).await?;
    let base = root.join("pins/test");
    let dir = base.join("album");
    fs::create_dir_all(&dir).await?;
    let file = dir.join("0000.opus");
    fs::write(&file, vec![1; 300000]).await?;
    fs::write(dir.join("0001.opus"), vec![2; 300000]).await?;
    let owner = client(&root, false, false, 0).await?;
    let first = Profiles::default().seed(&owner, dir).await?;
    assert_eq!(first.info()?.trackers, discovery::trackers());
    let hash = first
        .magnet()?
        .strip_prefix(MAGNET)
        .unwrap()
        .split('&')
        .next()
        .unwrap()
        .to_string();
    sqlx::query("INSERT INTO album_seeds VALUES(?,'[]',1)")
        .bind(&hash)
        .execute(&db)
        .await?;
    sqlx::query("INSERT INTO album_metainfo VALUES(?,?)")
        .bind(&hash)
        .bind(first.metainfo()?)
        .execute(&db)
        .await?;
    save(&mut *db.acquire().await?, &hash, &first).await?;
    first.remove().await?;
    owner.shutdown().await?;
    let owner = client(&root, false, false, 0).await?;
    let restore = || open(&db, &owner, &base, &hash, true);
    let unchanged = restore().await?.unwrap();
    assert_eq!(unchanged.info()?.trackers, discovery::trackers());
    assert_eq!(
        save(&mut *db.acquire().await?, &hash, &unchanged).await?,
        (4, 0)
    );
    unchanged.remove().await?;
    let replacement = base.join("new");
    fs::write(&replacement, vec![1; 300000]).await?;
    fs::rename(&replacement, &file).await?;
    let changed = restore().await?.unwrap();
    assert_eq!(
        save(&mut *db.acquire().await?, &hash, &changed).await?,
        (2, 2)
    );
    changed.remove().await?;
    sqlx::query("UPDATE album_resume SET snapshot=x'00'")
        .execute(&db)
        .await?;
    let corrupt = restore().await?.unwrap();
    assert_eq!(
        save(&mut *db.acquire().await?, &hash, &corrupt).await?,
        (0, 4)
    );
    corrupt.remove().await?;
    fs::write(&replacement, vec![3; 300000]).await?;
    fs::rename(&replacement, &file).await?;
    assert!(restore().await.is_err());
    assert!(owner.torrents().is_empty());
    assert_eq!(fs::read(file).await?, vec![3; 300000]);
    sqlx::query("DELETE FROM album_seeds WHERE hash=?")
        .bind(&hash)
        .execute(&db)
        .await?;
    assert!(restore().await?.is_none());
    assert_eq!(
        sqlx::query_scalar::<_, i64>("SELECT count(*) FROM album_resume")
            .fetch_one(&db)
            .await?,
        0
    );
    Ok(())
}
