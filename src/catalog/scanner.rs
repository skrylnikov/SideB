use super::tags::probe;
use super::*;
use std::time::UNIX_EPOCH;

// Completed imports are outside the music root. Refresh only files that were
// already indexed, without walking active downloads or restarting jobs.
pub async fn refresh_imports(db: &SqlitePool, downloads: &Path) -> anyhow::Result<usize> {
    let root = downloads.canonicalize()?;
    let rows = sqlx::query_as::<_, (String, String, String)>(
        "SELECT id,path,stamp FROM files WHERE available=1 AND (stamp NOT LIKE 'v2-%' OR json_type(tags,'$.tagArtists') IS NULL OR json_type(tags,'$.tagComposers') IS NULL)",
    )
    .fetch_all(db)
    .await?;
    let done: std::collections::HashSet<String> =
        sqlx::query_scalar("SELECT id FROM jobs WHERE status='done'")
            .fetch_all(db)
            .await?
            .into_iter()
            .collect();
    let mut count = 0;
    // A completed torrent may have been catalogued as one FLAC before CUE support.
    let mut folders =
        std::collections::HashMap::<PathBuf, std::collections::HashSet<PathBuf>>::new();
    let imported = sqlx::query_scalar::<_, String>(
        "SELECT path FROM files WHERE available=1 AND instr(path,?)=1 AND tags->>'format'='flac'",
    )
    .bind(format!("{}/", root.display()))
    .fetch_all(db)
    .await?;
    for path in imported {
        let file = Path::new(&path);
        let Some(job) = file
            .strip_prefix(&root)
            .ok()
            .and_then(|r| r.iter().next())
            .and_then(|v| v.to_str())
        else {
            continue;
        };
        if done.contains(job) {
            let image = cue::source(file);
            if let Some(dir) = image.parent() {
                folders
                    .entry(dir.to_owned())
                    .or_default()
                    .insert(image.to_owned());
            }
        }
    }
    let task = "CUE в загрузках";
    sqlx::query("DELETE FROM operation_errors WHERE task=?")
        .bind(task)
        .execute(db)
        .await?;
    let mut sheets = std::collections::HashMap::new();
    for (dir, images) in folders {
        if dir.canonicalize().ok().as_deref() != Some(&dir) {
            continue;
        }
        let Ok(entries) = dir.read_dir() else {
            continue;
        };
        for entry in entries.flatten() {
            let p = entry.path();
            if p.extension().is_some_and(|x| x.eq_ignore_ascii_case("cue"))
                && entry.file_type().is_ok_and(|t| t.is_file())
            {
                read_sheet(db, task, &p, &mut sheets).await?;
            }
        }
        for (image, sheet) in sheets.drain() {
            if images.contains(&image)
                && let Some(sheet) = sheet
                && let Some(path) = image.to_str()
            {
                count += index_file(db, task, path, "flac", Some(sheet), &mut Default::default())
                    .await?
                    .unwrap_or_default();
            }
        }
    }
    for (id, path, stamp) in rows {
        let file = Path::new(&path);
        let Ok(rel) = file.strip_prefix(&root) else {
            continue;
        };
        let Some(job) = rel.iter().next().and_then(|v| v.to_str()) else {
            continue;
        };
        if !done.contains(job) || file.canonicalize().ok().as_deref() != Some(file) {
            continue;
        }
        let Ok(metadata) = file.metadata() else {
            continue;
        };
        let Ok(tags) = inspect(file).await else {
            continue;
        };
        let new_stamp = file_stamp(&metadata)?;
        let result =
            sqlx::query("UPDATE files SET stamp=?,tags=? WHERE id=? AND stamp=? AND available=1")
                .bind(new_stamp)
                .bind(tags.to_string())
                .bind(id)
                .bind(stamp)
                .execute(db)
                .await?;
        count += result.rows_affected() as usize;
    }
    Ok(count)
}

pub(crate) fn file_stamp(m: &std::fs::Metadata) -> anyhow::Result<String> {
    Ok(format!(
        "v2-{}-{}",
        m.len(),
        m.modified()?.duration_since(UNIX_EPOCH)?.as_nanos()
    ))
}

async fn read_sheet(
    db: &SqlitePool,
    task: &str,
    p: &Path,
    sheets: &mut std::collections::HashMap<PathBuf, Option<cue::Sheet>>,
) -> anyhow::Result<()> {
    match cue::read(p) {
        Ok(Some((image, sheet))) => {
            if let Some(Some(existing)) = sheets.get(&image)
                && existing.digest == sheet.digest
            {
                return Ok(());
            }
            if sheets.insert(image.clone(), Some(sheet)).is_some() {
                sheets.insert(image, None);
                operations::issue(
                    db,
                    task,
                    &p.display().to_string(),
                    "Несколько CUE для одного образа",
                )
                .await?;
            }
        }
        Ok(None) => {}
        Err(err) => {
            operations::issue(db, task, &p.display().to_string(), &format!("CUE — {err}")).await?
        }
    }
    Ok(())
}

async fn index_file(
    db: &SqlitePool,
    task: &str,
    path: &str,
    ext: &str,
    sheet: Option<cue::Sheet>,
    seen: &mut std::collections::HashSet<String>,
) -> anyhow::Result<Option<usize>> {
    let p = Path::new(path);
    let stamp = file_stamp(&p.metadata()?)?;
    let split_stamp = format!(
        "{stamp}-cue-{}",
        sheet.as_ref().map_or("embedded", |s| &s.digest)
    );
    let lower = format!("{path}/.sideb-cue-");
    let upper = format!("{path}/.sideb-cue.");
    if sheet.is_none() {
        let old:bool=sqlx::query_scalar(
            "SELECT EXISTS(SELECT 1 FROM files WHERE path=? AND stamp=? AND available=1
             AND json_type(tags,'$.tagArtists') IS NOT NULL AND json_type(tags,'$.tagComposers') IS NOT NULL)"
        )
                .bind(path).bind(&stamp).fetch_one(db).await?;
        if old {
            seen.insert(path.to_owned());
            return Ok(Some(0));
        }
    }
    if sheet.is_some() || ext == "flac" {
        let cached = sqlx::query_scalar::<_, String>(
            "SELECT path FROM files WHERE path>=? AND path<? AND stamp=? AND available=1",
        )
        .bind(&lower)
        .bind(&upper)
        .bind(&split_stamp)
        .fetch_all(db)
        .await?;
        if !cached.is_empty() {
            seen.extend(cached);
            return Ok(Some(0));
        }
    }
    let (tags, data) = match probe(p).await {
        Ok(v) => v,
        Err(err) => {
            operations::issue(db, task, path, &format!("ffprobe — {err}")).await?;
            return Ok(None);
        }
    };
    let sheet = if sheet.is_none() && ext == "flac" {
        cue::embedded(&data)
    } else {
        Ok(sheet)
    };
    let rows = match sheet.and_then(|sheet| sheet.map(|s| s.split(p, &tags)).transpose()) {
        Ok(Some(rows)) => rows,
        Ok(None) => vec![(path.to_owned(), tags)],
        Err(err) => {
            operations::issue(db, task, path, &format!("CUE — {err}")).await?;
            return Ok(None);
        }
    };
    let count = rows.len();
    let mut tx = db.begin().await?;
    // Replace the whole image atomically, including tracks removed from a sheet.
    if ext == "flac" || rows.len() > 1 {
        sqlx::query("UPDATE files SET available=0 WHERE path>=? AND path<? AND stamp LIKE '%-cue-%' AND available=1")
                .bind(&lower).bind(&upper).execute(&mut *tx).await?;
    }
    if rows.len() > 1 {
        sqlx::query("UPDATE files SET available=0 WHERE path=? AND available=1")
            .bind(path)
            .execute(&mut *tx)
            .await?;
    }
    for (key, tags) in rows {
        let version = if key != path {
            // Preserve ratings and playlists if an INDEX time is corrected.
            let prefix = format!("{lower}{:0>2}", tags["track"].as_str().unwrap());
            sqlx::query("UPDATE files SET path=? WHERE path>=? AND path<? AND stamp LIKE '%-cue-%' AND path<>?")
                    .bind(&key).bind(format!("{prefix}-")).bind(format!("{prefix}.")).bind(&key).execute(&mut *tx).await?;
            &split_stamp
        } else {
            &stamp
        };
        sqlx::query("INSERT INTO files(id,path,stamp,tags) VALUES(?,?,?,?) ON CONFLICT(path) DO UPDATE SET stamp=excluded.stamp,tags=excluded.tags,available=1")
                .bind(uuid::Uuid::new_v4().to_string()).bind(&key).bind(version).bind(tags.to_string()).execute(&mut *tx).await?;
        seen.insert(key);
    }
    tx.commit().await?;
    Ok(Some(count))
}

// Reconcile before restoring shares or serving requests. Keep IDs for returning libraries.
pub async fn retain_sources(
    db: &SqlitePool,
    music: &[PathBuf],
    downloads: &Path,
) -> anyhow::Result<()> {
    let downloads = downloads.canonicalize()?;
    let mut tx = db.begin().await?;
    let paths = sqlx::query_scalar::<_, String>(
        "SELECT path FROM files f WHERE available=1 AND NOT EXISTS
         (SELECT 1 FROM saved_recordings WHERE file_id=f.id)",
    )
    .fetch_all(&mut *tx)
    .await?;
    for path in paths {
        let file = Path::new(&path);
        if !file.starts_with(&downloads) && !music.iter().any(|root| file.starts_with(root)) {
            sqlx::query("UPDATE files SET available=0 WHERE path=?")
                .bind(path)
                .execute(&mut *tx)
                .await?;
        }
    }
    tx.commit().await?;
    Ok(())
}

pub async fn scan(db: &SqlitePool, root: &Path) -> anyhow::Result<usize> {
    let root = root.canonicalize()?;
    anyhow::ensure!(root.is_dir(), "missing music directory");
    let mut seen = std::collections::HashSet::new();
    let mut complete = true;
    let mut failed = std::collections::HashSet::new();
    let task = format!("Чтение файлов · {}", root.display());
    sqlx::query("DELETE FROM operation_errors WHERE task=?")
        .bind(&task)
        .execute(db)
        .await?;
    let mut sheets = std::collections::HashMap::new();
    let mut audio = Vec::new();
    for entry in walkdir::WalkDir::new(&root).min_depth(1) {
        let Ok(e) = entry else {
            let err = entry.unwrap_err();
            operations::issue(
                db,
                &task,
                &err.path().unwrap_or(&root).display().to_string(),
                &err.to_string(),
            )
            .await?;
            complete = false;
            continue;
        };
        let p = e.path();
        if !e.file_type().is_file() {
            continue;
        }
        let ext = p
            .extension()
            .and_then(|v| v.to_str())
            .unwrap_or_default()
            .to_ascii_lowercase();
        match ext.as_str() {
            "cue" => read_sheet(db, &task, p, &mut sheets).await?,
            "mp3" | "flac" | "m4a" | "opus" | "ape" | "wv" | "wav" => {
                audio.push((e.into_path(), ext))
            }
            _ => {}
        }
    }
    for (p, ext) in audio {
        let Some(path) = p.to_str() else { continue };
        let sheet = match sheets.remove(&p) {
            Some(None) => {
                failed.insert(p);
                continue;
            }
            other => other.flatten(),
        };
        if sheet.is_none() && matches!(ext.as_str(), "ape" | "wv") {
            continue;
        }
        if index_file(db, &task, path, &ext, sheet, &mut seen)
            .await?
            .is_none()
        {
            failed.insert(p);
        }
    }
    if complete {
        for path in sqlx::query_scalar::<_, String>("SELECT path FROM files WHERE available=1")
            .fetch_all(db)
            .await?
        {
            let file = Path::new(&path);
            // Preserve the last good rows for an unreadable image and its virtual CUE tracks.
            if file.starts_with(&root)
                && !seen.contains(&path)
                && !failed.contains(file)
                && !file.parent().is_some_and(|p| failed.contains(p))
            {
                sqlx::query("UPDATE files SET available=0 WHERE path=?")
                    .bind(path)
                    .execute(db)
                    .await?;
            }
        }
    }
    Ok(seen.len())
}

#[tokio::test]
async fn scan_isolates_bad_audio_and_removed_sources() -> anyhow::Result<()> {
    let temp = tempfile::tempdir()?;
    let root = temp.path().canonicalize()?;
    let music = root.join("music");
    let downloads = root.join("downloads");
    std::fs::create_dir(&music)?;
    std::fs::create_dir(&downloads)?;
    let db = SqlitePool::connect("sqlite::memory:").await?;
    init(&db).await?;
    for (id, path) in [
        ("gone", "music/gone.flac"),
        ("bad", "music/bad.mp3"),
        ("other", "music2/song.flac"),
        ("job", "downloads/t/song.flac"),
        ("saved", "library/saved.opus"),
    ] {
        sqlx::query("INSERT INTO files(id,path,stamp,tags) VALUES(?,?,'old','{}')")
            .bind(id)
            .bind(root.join(path).to_str())
            .execute(&db)
            .await?;
    }
    sqlx::query(
        "INSERT INTO saved_recordings(remote,version,target,upgrade,original,title,file_id,state)
        VALUES('mesh','1',160,0,0,'title','saved','saved')",
    )
    .execute(&db)
    .await?;
    let visible = || {
        sqlx::query_scalar::<_, String>("SELECT id FROM files WHERE available ORDER BY id")
            .fetch_all(&db)
    };
    retain_sources(&db, std::slice::from_ref(&music), &downloads).await?;
    assert_eq!(visible().await?, ["bad", "gone", "job", "saved"]);
    std::fs::write(music.join("bad.mp3"), b"broken")?;
    scan(&db, &music).await?;
    assert_eq!(visible().await?, ["bad", "job", "saved"]);
    retain_sources(&db, &[], &downloads).await?;
    assert_eq!(visible().await?, ["job", "saved"]);
    Ok(())
}
