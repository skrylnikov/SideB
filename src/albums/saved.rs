// Only explicit saves enter the managed library. Playback caches stay disposable.
use super::*;
use crate::{operations, quality};
use axum::extract::State;
use serde::Deserialize;

#[derive(Deserialize)]
pub struct Save {
    id: String,
    version: String,
    target: u16,
    upgrade: bool,
    original: bool,
    economy: bool,
}
pub async fn enqueue(State(s): State<App>, Json(data): Json<Save>) -> crate::Result<StatusCode> {
    if !matches!(data.target, 0 | 128 | 160) {
        return Ok(StatusCode::BAD_REQUEST);
    }
    let Some(offer) = offered(&data.id, &data.version).await else {
        return Ok(StatusCode::CONFLICT);
    };
    let r=sqlx::query("INSERT INTO saved_recordings(remote,version,target,upgrade,original,economy,title,state)
    VALUES(?,?,?,?,?,?,?,'queued') ON CONFLICT(remote) DO UPDATE SET version=excluded.version,target=excluded.target,
    upgrade=excluded.upgrade,original=excluded.original,economy=excluded.economy,state='queued',retry=0 WHERE state!='working'")
        .bind(data.id).bind(serde_json::to_string(&offer)?).bind(data.target as i64)
        .bind(data.upgrade).bind(data.original).bind(data.economy).bind(offer.title).execute(&s.db).await?;
    Ok(if r.rows_affected() == 1 {
        StatusCode::ACCEPTED
    } else {
        StatusCode::CONFLICT
    })
}

pub async fn list(State(s): State<App>) -> crate::Result<Json<Value>> {
    let rows=sqlx::query_as::<_,(String,String,String,Option<String>)>("SELECT remote,title,state,tags->'lineage' FROM saved_recordings LEFT JOIN files ON files.id=file_id ORDER BY saved_recordings.rowid DESC LIMIT 100").fetch_all(&s.db).await?;
    Ok(Json(json!(
        rows.into_iter()
            .map(|(id, title, state, lineage)| {
                let history: Value = lineage
                    .and_then(|s| serde_json::from_str(&s).ok())
                    .unwrap_or_default();
                json!({"id":id,"title":title,"state":state,"lineage":history})
            })
            .collect::<Vec<_>>()
    )))
}

async fn latest(c: &Config, id: &str) -> Result<Offer> {
    let reply=timeout(Duration::from_secs(8),mesh::local_node(&c.socket,&json!({"op":"search","query":{"limit":1,"filters":[
        {"op":"eq","field":"recording_key","value":id},{"op":"eq","field":"published","value":1},
        {"op":"contains","field":"available_to","value":c.source}
    ]}}))).await??;
    let hit = &reply["hits"][0];
    ensure!(
        hit["id"] == id && reply["partial"] == false,
        "no current offer"
    );
    Offer::parse(hit).context("no variants")
}
type Job = (
    String,
    String,
    i64,
    bool,
    bool,
    Option<String>,
    Option<i64>,
    bool,
);
async fn store(s: &App, c: &Config, job: &Job) -> Result<()> {
    let (id, raw, target, upgrade, original, old_id, previous, economy) = job;
    let community = valid(id, "mesh");
    ensure!(community || valid(id, c.peer), "invalid source");
    let wanted = if *original || *target == 0 {
        10000
    } else {
        *target
    };
    let offer = if community {
        serde_json::from_str(raw)?
    } else if previous.is_some() || raw.is_empty() {
        latest(c, id).await?
    } else {
        serde_json::from_str(raw)?
    };
    let root = s.data.join("albums");
    let mut ranked = offer.ranked(
        &root,
        id,
        if wanted == 10000 { 0 } else { wanted as u16 },
        true,
    );
    if wanted == 10000 {
        ranked.sort_by_key(|v| v.format != "flac")
    }
    ranked.retain(|v| {
        if *target == 0 && !v.original {
            return false;
        }
        previous.is_none_or(|q| {
            let next = i64::from(v.quality());
            if q >= wanted {
                return !v.repeated()
                    && next >= wanted
                    && matches!(v.format.as_str(), "flac" | "opus");
            }
            next > q
        })
    });
    if ranked.is_empty() {
        sqlx::query("UPDATE saved_recordings SET version=CASE WHEN remote LIKE 'mesh-%' THEN version ELSE '' END, state=CASE WHEN upgrade THEN 'waiting' WHEN file_id IS NULL THEN 'missing' ELSE 'limited' END,retry=unixepoch()+1800 WHERE remote=?").bind(id).execute(&s.db).await?;
        return Ok(());
    };
    let mut picked = None;
    for v in &ranked {
        if let Ok(handle) = fetch(&root, v, &v.key(id)).await
            && let Ok(src) = complete(handle).await
        {
            picked = Some((v, src));
            break;
        }
    }
    let (selected, src) = picked.context("нет доступной версии")?;
    let input = catalog::inspect(&src).await?;
    let mut resolved = selected.clone();
    if selected.legacy() {
        resolved.format = src
            .extension()
            .and_then(|e| e.to_str())
            .context("missing format")?
            .to_owned();
        resolved.bytes = src.metadata()?.len() as usize;
        resolved.rate = (input["bitrate"].as_u64().unwrap_or_default() / 1000).min(10000) as u32;
    }
    let v = &resolved;
    ensure!(
        matches!(
            (v.format.as_str(), input["codec"].as_str()),
            ("flac", Some("flac"))
                | ("opus", Some("opus"))
                | ("mp3", Some("mp3"))
                | ("m4a", Some("aac" | "alac"))
        ),
        "wrong codec"
    );
    let dir = s.data.join("library");
    fs::create_dir_all(&dir).await?;
    let dir = dir.canonicalize()?;
    let file_id = old_id
        .clone()
        .unwrap_or_else(|| uuid::Uuid::new_v4().to_string());
    let tmp = tempfile::NamedTempFile::new_in(&dir)?;
    let mut transcode = *target != 0 && v.format == "flac";
    // Try only first-generation, high-rate MP3/AAC. Check the actual output
    // because VBR, tags and container overhead make rate estimates imprecise.
    let trial = *economy
        && *target != 0
        && v.original
        && matches!(input["codec"].as_str(), Some("mp3" | "aac"))
        && input["bitrate"].as_u64().unwrap_or_default() >= 240_000;
    if transcode || trial {
        quality::encode(&src, tmp.path(), *target as u16).await?;
        transcode |= tmp.path().metadata()?.len() * 4 <= src.metadata()?.len() * 3;
    }
    let ext = if transcode { "opus" } else { v.format.as_str() };
    let dest = dir.join(format!("{}.{ext}", uuid::Uuid::new_v4()));
    // Managed library files and the torrent cache can share one immutable
    // inode. Eviction unlinks only the cache entry. Keep cross-volume support.
    if transcode || fs::hard_link(&src, &dest).await.is_err() {
        if !transcode {
            fs::copy(&src, tmp.path()).await?;
        }
        tmp.into_temp_path().persist_noclobber(&dest)?;
    }
    let mut tags = catalog::inspect(&dest).await?;
    if !transcode {
        tags["meshVariant"] = json!(v.version());
    }
    let mut history = v.lineage();
    if transcode {
        history.push(variants::Stage {
            format: "opus".into(),
            rate: *target as u32,
        });
    }
    let repeated = v.repeated() || (transcode && v.format != "flac");
    tags["lineage"] = json!(history);
    if input["title"] == v.key(id)
        || tags["title"] == dest.file_stem().unwrap().to_string_lossy().as_ref()
    {
        tags["title"] = json!(offer.title)
    }
    let stamp = catalog::file_stamp(&dest.metadata()?)?;
    let mut archived = None;
    if transcode && *original && v.format == "flac" {
        let archive = s.data.join("originals");
        fs::create_dir_all(&archive).await?;
        let dest = archive.canonicalize()?.join(format!("{}.flac", v.key(id)));
        if !dest.exists() && fs::hard_link(&src, &dest).await.is_err() {
            let copy = tempfile::NamedTempFile::new_in(&archive)?;
            fs::copy(&src, copy.path()).await?;
            copy.persist_noclobber(&dest)?;
        }
        ensure!(
            dest.canonicalize()? == dest && dest.metadata()?.len() == v.bytes as u64,
            "unexpected archive"
        );
        archived = Some((dest.clone(), catalog::file_stamp(&dest.metadata()?)?));
    }
    let mut tx = s.db.begin().await?;
    let old = sqlx::query_as::<_, (String, String)>("SELECT path,stamp FROM files WHERE id=?")
        .bind(&file_id)
        .fetch_optional(&mut *tx)
        .await?;
    sqlx::query("INSERT INTO files(id,path,stamp,tags) VALUES(?,?,?,?) ON CONFLICT(id) DO UPDATE SET path=excluded.path,stamp=excluded.stamp,tags=excluded.tags,available=1")
        .bind(&file_id).bind(dest.to_str().context("library path")?).bind(&stamp).bind(tags.to_string()).execute(&mut *tx).await?;
    if let Some((path, stamp)) = archived {
        sqlx::query("INSERT INTO track_originals VALUES(?,?,?) ON CONFLICT(file_id) DO UPDATE SET path=excluded.path,stamp=excluded.stamp")
            .bind(&file_id).bind(path.to_str().context("original path")?).bind(stamp).execute(&mut *tx).await?;
    }
    let q = if transcode && !*original && !trial {
        (*target).min(i64::from(v.quality()))
    } else {
        v.quality() as i64
    };
    let state = if q >= wanted && (!repeated || !*upgrade) {
        "saved"
    } else if *upgrade {
        "waiting"
    } else {
        "limited"
    };
    sqlx::query("UPDATE saved_recordings SET file_id=?,quality=?,state=?,retry=unixepoch()+1800 WHERE remote=?")
        .bind(&file_id).bind(q).bind(state).bind(id).execute(&mut *tx).await?;
    tx.commit().await?;
    // Only retire an unchanged, managed lossy copy, never a user's source.
    if let Some((old, stamp)) = old {
        let path = Path::new(&old);
        if path.parent() == Some(&dir)
            && path.extension().is_some_and(|e| e == "opus")
            && path
                .metadata()
                .ok()
                .and_then(|m| catalog::file_stamp(&m).ok())
                .as_ref()
                == Some(&stamp)
        {
            let _ = fs::rename(
                path,
                s.data
                    .join("cache")
                    .join(format!("retired-{}.opus", uuid::Uuid::new_v4())),
            )
            .await;
        }
    }
    Ok(())
}
async fn queue(s: &App, c: &Config) -> Result<()> {
    sqlx::query("UPDATE saved_recordings SET state='queued' WHERE state='working'")
        .execute(&s.db)
        .await?;
    loop {
        let row=sqlx::query_as::<_,Job>("UPDATE saved_recordings SET state='working' WHERE remote=(SELECT remote FROM saved_recordings WHERE state IN ('queued','waiting','retry') AND retry<=unixepoch() ORDER BY retry LIMIT 1) RETURNING remote,version,target,upgrade,original,file_id,quality,economy").fetch_optional(&s.db).await?;
        if let Some(job) = row {
            if let Err(e) = store(s, c, &job).await {
                sqlx::query("UPDATE saved_recordings SET state='retry',retry=unixepoch()+600 WHERE remote=?").bind(&job.0).execute(&s.db).await?;
                operations::issue(&s.db, "Сохранение", &job.0, &e.to_string()).await?;
            } else {
                sqlx::query("DELETE FROM operation_errors WHERE task='Сохранение' AND item=?")
                    .bind(&job.0)
                    .execute(&s.db)
                    .await?;
            }
        } else {
            tokio::time::sleep(Duration::from_secs(2)).await
        }
    }
}
pub async fn worker(s: App) {
    let Some(c) = Config::load() else { return };
    while let Err(e) = queue(&s, &c).await {
        eprintln!("library queue {e:#}");
        tokio::time::sleep(Duration::from_secs(10)).await;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Arc;
    async fn mock_offer(data: &Path, second: &str, high: &Variant) -> Result<PathBuf> {
        let socket = data.join(format!("{}.sock", high.format));
        let listener = tokio::net::UnixListener::bind(&socket)?;
        let reply = json!({"partial":false,"hits":[{"id":second,"fields":{"variants":serde_json::to_string(&vec![high])?}}]});
        tokio::spawn(async move {
            use tokio::io::AsyncBufReadExt;
            let (mut stream, _) = listener.accept().await.unwrap();
            let mut line = String::new();
            tokio::io::BufReader::new(&mut stream)
                .read_line(&mut line)
                .await
                .unwrap();
            stream
                .write_all(reply.to_string().as_bytes())
                .await
                .unwrap();
        });
        Ok(socket)
    }
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn publish_download_save() -> Result<()> {
        let tmp = tempfile::tempdir()?;
        let data = tmp.path().canonicalize()?;
        let root = data.join("albums");
        fs::create_dir(&root).await?;
        let db = sqlx::SqlitePool::connect("sqlite::memory:").await?;
        catalog::init(&db).await?;
        let s = Arc::new(crate::Server {
            data: data.clone(),
            db,
            music: vec![data.clone()],
            work: root.clone(),
            downloads: data.clone(),
            password: String::new(),
            session: String::new(),
            transfers: Default::default(),
            recommendations: Default::default(),
            scan: Default::default(),
            convert: Default::default(),
            providers: crate::providers::Providers::new()?,
            mesh: Default::default(),
        });
        let config = Config {
            source: "mac".into(),
            peer: "nas",
            socket: PathBuf::new(),
        };
        let path = data.join("original.flac");
        assert!(
            std::process::Command::new("ffmpeg")
                .args([
                    "-v",
                    "error",
                    "-f",
                    "lavfi",
                    "-i",
                    "anoisesrc=duration=4:seed=5",
                    "-metadata",
                    "title=Loop"
                ])
                .arg(&path)
                .status()?
                .success()
        );
        let id = document("nas", "loop");
        let files = vec![(
            id.clone(),
            path.display().to_string(),
            catalog::file_stamp(&path.metadata()?)?,
            String::new(),
        )];
        let profiles = Profiles {
            small_pieces: true,
            artwork: false,
            standard: true,
            compact: Some(64),
            unified: false,
            dual: false,
            original: true,
        };
        let owner = client(&root, false, false, 0).await?;
        let mut release = publish(&root, &files, &owner, profiles, None).await?;
        assert_eq!(release.torrent.info()?.piece_size, 32 << 10);
        let hash = release.hash()?;
        store_seed(&s.db, &members(&files), &release, profiles, None).await?;
        let response = webseed::manifest(State(s.clone()), Param(hash.clone())).await;
        assert_eq!(response.status(), StatusCode::OK);
        let body = axum::body::to_bytes(response.into_body(), 1 << 20).await?;
        let manifest: Value = serde_json::from_slice(&body)?;
        let ticket = manifest["ticket"].as_str().unwrap();
        let manager = SEEDS.read().await;
        manager.active.lock().await.insert(hash.clone(), release);
        for (name, status) in [
            ("0000.opus", 206),
            ("0002.flac", 404),
            ("../0000.opus", 404),
        ] {
            let req = Request::builder()
                .header("range", "bytes=0-3")
                .body(axum::body::Body::empty())?;
            let reply = webseed::file(Param((ticket.to_owned(), name.to_owned())), req).await;
            assert_eq!(reply.status().as_u16(), status);
            if status == 206 {
                assert_eq!(
                    &axum::body::to_bytes(reply.into_body(), 4).await?[..],
                    b"OggS"
                );
            }
        }
        release = manager.active.lock().await.remove(&hash).unwrap();
        drop(manager);
        sqlx::query("DELETE FROM album_seeds WHERE hash=?")
            .bind(&hash)
            .execute(&s.db)
            .await?;
        let offer = Offer {
            title: "Loop".into(),
            variants: release.variants[0].clone(),
        };
        assert_eq!(offer.variants.len(), 3);
        assert_eq!(offer.ranked(&root, &id, 64, false)[0].rate, 64);
        assert_eq!(offer.ranked(&root, &id, 160, false)[0].rate, 160);
        assert_eq!(offer.ranked(&root, &id, 0, false)[0].format, "flac");
        let orig = &offer.variants[2];
        let peers = vec![SocketAddr::from((
            [127, 0, 0, 1],
            owner.local_addr().port(),
        ))];
        let file = timeout(
            Duration::from_secs(20),
            transfer::receive(
                &root,
                orig,
                &orig.key(&id),
                tokio::sync::watch::channel(Default::default()).0,
                false,
                peers,
            ),
        )
        .await??;
        assert_eq!(fs::read(&path).await?, fs::read(file).await?);
        assert_eq!(offer.ranked(&root, &id, 64, true)[0].format, "flac");
        sqlx::query("INSERT INTO saved_recordings(remote,version,target,upgrade,original,title,state) VALUES(?,'',160,1,1,'Loop','working')").bind(&id).execute(&s.db).await?;
        store(
            &s,
            &config,
            &(
                id.clone(),
                serde_json::to_string(&offer)?,
                160,
                true,
                true,
                None,
                None,
                false,
            ),
        )
        .await?;
        let (format,title,state):(String,String,String)=sqlx::query_as("SELECT tags->>'format',tags->>'title',state FROM files JOIN saved_recordings ON file_id=id").fetch_one(&s.db).await?;
        assert_eq!(
            (format, title, state),
            ("opus".into(), "Loop".into(), "saved".into())
        );
        assert_eq!(
            fs::read(&path).await?,
            fs::read(
                data.join("originals")
                    .join(format!("{}.flac", orig.key(&id)))
            )
            .await?
        );
        // A peer can offer an MP3 as the only source. The policy belongs to
        // the queued save, and republishing must keep the original lineage.
        let mp3 = data.join("input.mp3");
        assert!(
            std::process::Command::new("ffmpeg")
                .args(["-v", "error", "-i"])
                .arg(&path)
                .args(["-b:a", "320k"])
                .arg(&mp3)
                .status()?
                .success()
        );
        let source = Variant {
            format: "mp3".into(),
            rate: 320,
            bytes: mp3.metadata()?.len() as usize,
            parents: vec![],
            original: true,
            hash: "c".repeat(64),
            index: 0,
        };
        for (strategy, target, economy) in [
            ("careful", 160, false),
            ("archive", 0, false),
            ("economy", 160, true),
        ] {
            let key = document("nas", strategy);
            let audio = root.join(format!("{}.mp3", source.key(&key)));
            fs::copy(&mp3, &audio).await?;
            let mp3_offer = Offer {
                title: "Loop".into(),
                variants: vec![source.clone()],
            };
            sqlx::query("INSERT INTO saved_recordings(remote,version,target,upgrade,original,title,state) VALUES(?,'',?,1,0,'Loop','working')").bind(&key).bind(target).execute(&s.db).await?;
            store(
                &s,
                &config,
                &(
                    key.clone(),
                    serde_json::to_string(&mp3_offer)?,
                    target,
                    true,
                    false,
                    None,
                    None,
                    economy,
                ),
            )
            .await?;
            let row:Row=sqlx::query_as("SELECT id,path,stamp,tags FROM files JOIN saved_recordings ON file_id=id WHERE remote=?").bind(&key).fetch_one(&s.db).await?;
            let info: Value = serde_json::from_str(&row.3)?;
            assert_eq!(info["lineage"][0]["format"], "mp3");
            if economy {
                assert_eq!(info["lineage"][1]["format"], "opus");
                assert!(fs::metadata(&row.1).await?.len() * 4 <= mp3.metadata()?.len() * 3);
                let repost = publish(
                    &root,
                    std::slice::from_ref(&row),
                    &owner,
                    Profiles::default(),
                    None,
                )
                .await?;
                let copy = &repost.variants[0][0];
                assert!(!copy.original && copy.repeated());
                assert_eq!(copy.parents[0].rate, 320);
                repost.torrent.remove().await?;
                let socket = mock_offer(&data, &key, orig).await?;
                fs::copy(&path, root.join(format!("{}.flac", orig.key(&key)))).await?;
                store(
                    &s,
                    &Config {
                        socket,
                        source: "mac".into(),
                        peer: "nas",
                    },
                    &(
                        key.clone(),
                        String::new(),
                        160,
                        true,
                        false,
                        Some(row.0.clone()),
                        Some(160),
                        true,
                    ),
                )
                .await?;
                let clean:(String,String,String)=sqlx::query_as("SELECT id,tags->>'$.lineage[0].format',state FROM files JOIN saved_recordings ON file_id=id WHERE remote=?").bind(&key).fetch_one(&s.db).await?;
                assert_eq!(clean, (row.0, "flac".into(), "saved".into()));
            } else {
                assert_eq!(fs::read(&row.1).await?, fs::read(&mp3).await?);
            }
        }
        let mut mp3_192 = source;
        mp3_192.rate = 192;
        mp3_192.bytes = 1;
        let compare = Offer {
            title: "Loop".into(),
            variants: vec![mp3_192, offer.variants[0].clone()],
        };
        assert_eq!(compare.ranked(&root, &id, 160, false)[0].format, "opus");
        // A newly available better copy replaces a low-quality managed file
        // without changing its ID, history or metadata edits.
        let second = document("nas", "upgrade");
        let low = &offer.variants[1];
        let cached = root.join(format!("{}.opus", low.key(&second)));
        fs::copy(release.dir.path.join("album").join(low.name()), &cached).await?;
        // The preferred entry is unusable, but another verified copy exists.
        let mut bad = low.clone();
        bad.index = 200;
        fs::write(root.join(format!("{}.opus", bad.key(&second))), b"short").await?;
        let choices = [bad, low.clone()];
        let selected = choose(&root, &second, &choices, true).await.unwrap();
        assert_eq!(selected.version(), low.version());
        let reply = serve_variant(
            &s,
            &second,
            selected,
            "apple-opus64",
            Request::builder()
                .header("range", "bytes=0-31")
                .body(axum::body::Body::empty())?,
        )
        .await?;
        assert_eq!(reply.status(), 206);
        assert_eq!(reply.headers()["content-type"], "audio/mp4");
        let body = axum::body::to_bytes(reply.into_body(), 32).await?;
        assert_eq!(&body[4..8], b"ftyp");
        let initial = Offer {
            title: "Loop".into(),
            variants: vec![low.clone()],
        };
        sqlx::query("INSERT INTO saved_recordings(remote,version,target,upgrade,original,title,state) VALUES(?,'',160,1,0,'Loop','working')").bind(&second).execute(&s.db).await?;
        store(
            &s,
            &config,
            &(
                second.clone(),
                serde_json::to_string(&initial)?,
                160,
                true,
                false,
                None,
                None,
                false,
            ),
        )
        .await?;
        let (file_id, old, state): (String, String, String) = sqlx::query_as(
            "SELECT id,path,state FROM files JOIN saved_recordings ON id=file_id WHERE remote=?",
        )
        .bind(&second)
        .fetch_one(&s.db)
        .await?;
        assert_eq!(state, "waiting");
        assert_eq!(cached.metadata()?.ino(), Path::new(&old).metadata()?.ino());
        fs::remove_file(&cached).await?;
        super::super::restore_cached(&s, &second, &initial).await;
        assert_eq!(cached.metadata()?.ino(), Path::new(&old).metadata()?.ino());
        assert_eq!(fs::read(&old).await?, fs::read(cached).await?);
        let high = &offer.variants[0];
        let high_path = root.join(format!("{}.opus", high.key(&second)));
        fs::copy(release.dir.path.join("album").join(high.name()), &high_path).await?;
        let socket = mock_offer(&data, &second, high).await?;
        store(
            &s,
            &Config { socket, ..config },
            &(
                second.clone(),
                String::new(),
                160,
                true,
                false,
                Some(file_id.clone()),
                Some(64),
                false,
            ),
        )
        .await?;
        let (new_id, new_path, state): (String, String, String) = sqlx::query_as(
            "SELECT id,path,state FROM files JOIN saved_recordings ON id=file_id WHERE remote=?",
        )
        .bind(&second)
        .fetch_one(&s.db)
        .await?;
        assert_eq!(file_id, new_id);
        assert_eq!(state, "saved");
        assert_eq!(fs::read(new_path).await?, fs::read(high_path).await?);
        release.dir.keep = true;
        let cache = data.join("cache");
        let ogg = cache.join(format!("{}-{}-v1-160.opus", files[0].0, files[0].2));
        let pinned = release.dir.path.join("album/0000.opus");
        use std::os::unix::fs::MetadataExt;
        let inode = pinned.metadata()?.ino();
        assert_eq!(pinned.metadata()?.nlink(), 1);
        let web =
            crate::quality::serve_ogg(&s, &files[0].0, &files[0].2, &path, 160, Request::default())
                .await?;
        assert_eq!(
            axum::body::to_bytes(web.into_body(), TRACK).await?,
            fs::read(&pinned).await?
        );
        assert!(!ogg.exists());
        release.torrent.remove().await?;
        drop(release);
        catalog::trim_to(&cache.join(".test"), 0)?;
        let again = publish(&root, &files, &owner, profiles, Some(&hash)).await?;
        assert_eq!(hash, again.hash()?);
        assert_eq!(pinned.metadata()?.ino(), inode);
        again.torrent.remove().await?;
        again.release().await?;
        assert_eq!(ogg.metadata()?.ino(), inode);
        catalog::trim_to(&cache.join(".test"), 0)?;
        assert!(!ogg.exists());
        // Before pins were introduced the approved hash used the original encoder.
        let legacy = publish(&root, &files, &owner, profiles, Some(&hash)).await?;
        assert_eq!(hash, legacy.hash()?);
        legacy.torrent.remove().await?;
        drop(legacy);

        // Start on iOS, reuse the finished MP4 in the seed, then restart
        // without any evictable files and recover the same v2 infohash.
        let mp4 = crate::quality::apple_opus(
            &s,
            &files[0].0,
            &files[0].2,
            &path,
            Some(160),
            4.0,
            Request::default(),
        )
        .await?;
        let body = axum::body::to_bytes(mp4.into_body(), TRACK).await?;
        assert_eq!(&body[4..8], b"ftyp");
        let web =
            crate::quality::serve_ogg(&s, &files[0].0, &files[0].2, &path, 64, Request::default())
                .await?;
        let compact = cache.join(format!("{}-{}-v1-64.opus", files[0].0, files[0].2));
        let compact_inode = compact.metadata()?.ino();
        let mut shared = publish(&root, &files, &owner, profiles, None).await?;
        assert_eq!(
            shared.dir.path.join("album/0001.opus").metadata()?.ino(),
            compact_inode
        );
        assert_eq!(
            axum::body::to_bytes(web.into_body(), TRACK).await?,
            fs::read(shared.dir.path.join("album/0001.opus")).await?
        );
        assert!(!compact.exists());
        let shared_hash = shared.hash()?;
        shared.dir.keep = true;
        shared.torrent.remove().await?;
        drop(shared);
        owner.close().await;
        catalog::trim_to(&cache.join(".test"), 0)?;
        let owner = client(&root, false, false, 0).await?;
        let restored = publish(&root, &files, &owner, profiles, Some(&shared_hash)).await?;
        assert_eq!(shared_hash, restored.hash()?);
        restored.torrent.remove().await?;
        restored.release().await?;
        owner.close().await;
        Ok(())
    }
}
