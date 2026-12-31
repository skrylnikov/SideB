// SiftMesh signs the whole envelope. Keep hints outside BEP 52's hashed info.
use super::*;

fn attach(raw: &[u8], tracks: &[Value]) -> Result<Vec<u8>> {
    ensure!(
        raw.starts_with(b"d") && raw.ends_with(b"e"),
        "invalid torrent"
    );
    let payload = serde_json::to_vec(tracks)?;
    let mut out = format!("d5:SideB{}:", payload.len()).into_bytes();
    out.extend(payload);
    out.extend_from_slice(&raw[1..]);
    ensure!(out.len() <= 512 << 10, "album manifest too large");
    Ok(out)
}

async fn fill(db: &sqlx::SqlitePool, hash: &str) -> Result<bool> {
    let Some(raw) = sqlx::query_scalar::<_, Vec<u8>>(
        "SELECT metainfo FROM album_metainfo JOIN album_seeds USING(hash) WHERE hash=? AND ready=1 AND substr(metainfo,1,8)<>?",
    )
    .bind(hash)
    .bind(b"d5:SideB".as_slice())
    .fetch_optional(db)
    .await?
    else {
        return Ok(false);
    };
    let rows = sqlx::query_as::<_, Row>("SELECT a.track,f.path,a.stamp,a.variants FROM album_variants a JOIN files f ON f.id=a.track AND f.stamp=a.stamp WHERE a.hash=? AND f.available=1 ORDER BY a.track")
        .bind(hash).fetch_all(db).await?;
    let mut tracks = Vec::new();
    for (id, path, stamp, variants) in rows {
        let indices: Vec<_> = serde_json::from_str::<Vec<Variant>>(&variants)?
            .into_iter()
            .filter(|v| v.format == "opus" && v.hash == hash)
            .map(|v| v.index)
            .collect();
        if indices.is_empty() {
            continue;
        }
        let Some((seconds,energy)) = sqlx::query_as::<_,(f64,Option<f64>)>(
            "SELECT CAST(tags->>'duration' AS REAL),CAST(tags->>'energy' AS REAL) FROM files JOIN album_variants a ON a.track=files.id AND a.stamp=files.stamp WHERE a.hash=? AND files.id=? AND files.stamp=? AND files.available=1")
            .bind(hash).bind(&id).bind(&stamp).fetch_optional(db).await? else {return Ok(false)};
        let path = Path::new(&path);
        ensure!(crate::cue::current(path, &stamp), "source changed");
        let levels = match crate::sound::waveform(db, &id, &stamp, path).await {
            Ok(levels) => levels,
            Err(error) => {
                let Some(opus) = SEEDS
                    .read()
                    .await
                    .active
                    .lock()
                    .await
                    .get(hash)
                    .map(|album| {
                        album
                            .dir
                            .path
                            .join("album")
                            .join(format!("{:04}.opus", indices[0]))
                    })
                else {
                    return Err(error);
                };
                crate::sound::published_waveform(&opus).await?
            }
        };
        ensure!(crate::cue::current(path, &stamp), "source changed");
        let ms = (seconds * 1000.).round() as u64;
        if (1..=86_400_000).contains(&ms) {
            tracks.push(json!({"indices":indices,"durationMs":ms,"energy":energy,"levels":levels}));
        }
    }
    if tracks.is_empty() {
        return Ok(false);
    }
    let body = attach(&raw, &tracks).or_else(|_| {
        for t in &mut tracks {
            t["levels"] = json!([]);
        }
        attach(&raw, &tracks)
    })?;
    let updated = sqlx::query("UPDATE album_metainfo SET metainfo=? WHERE hash=? AND metainfo=? AND EXISTS(SELECT 1 FROM album_seeds WHERE hash=? AND ready=1)")
        .bind(body).bind(hash).bind(raw).bind(hash).execute(db).await?;
    Ok(updated.rows_affected() == 1)
}

pub(super) async fn worker(s: App) {
    loop {
        match sqlx::query_scalar::<_,String>("SELECT hash FROM album_metainfo JOIN album_seeds USING(hash) WHERE ready=1 AND substr(metainfo,1,8)<>? ORDER BY length(metainfo)")
            .bind(b"d5:SideB".as_slice()).fetch_all(&s.db).await {
            Ok(hashes) => for hash in hashes {
                match fill(&s.db, &hash).await {
                    Ok(true) => if let Err(e) = mesh::community::refresh_album(&s, &hash).await {
                        eprintln!("album refresh {hash}: {e}");
                    },
                    Ok(false) => (),
                    Err(e) => eprintln!("playback metadata {hash}: {e}"),
                }
            },
            Err(e) => eprintln!("playback metadata: {e}"),
        }
        tokio::time::sleep(Duration::from_secs(30)).await;
    }
}

#[tokio::test]
async fn signed_hints_preserve_v2_and_match_only_approved_files() -> Result<()> {
    let tmp = tempfile::tempdir()?;
    let root = tmp.path().canonicalize()?;
    let db = sqlx::SqlitePool::connect("sqlite::memory:").await?;
    catalog::init(&db).await?;
    let owner = client(&root, false, false, 0).await?;
    let path = root.join("0000.opus");
    let status = std::process::Command::new("ffmpeg")
        .args([
            "-loglevel",
            "error",
            "-f",
            "lavfi",
            "-i",
            "anullsrc",
            "-t",
            "2",
            "-c:a",
            "libopus",
        ])
        .arg(&path)
        .status()?;
    assert!(status.success());
    assert_eq!(crate::sound::published_waveform(&path).await?.len(), 47);
    let stamp = catalog::file_stamp(&fs::metadata(&path).await?)?;
    let torrent = owner.seed_with(path.clone(), Version::V2, vec![]).await?;
    let uri = torrent.magnet()?;
    let hash = uri.strip_prefix(MAGNET).unwrap().split('&').next().unwrap();
    let raw = torrent.metainfo()?;
    sqlx::query("INSERT INTO files(id,path,stamp,tags) VALUES('id',?,?,?)")
        .bind(path.to_str())
        .bind(&stamp)
        .bind(r#"{"duration":10.25,"energy":0.41,"private":"secret"}"#)
        .execute(&db)
        .await?;
    sqlx::query("INSERT INTO album_seeds VALUES(?,'[]',1)")
        .bind(hash)
        .execute(&db)
        .await?;
    sqlx::query("INSERT INTO album_metainfo VALUES(?,?)")
        .bind(hash)
        .bind(&raw)
        .execute(&db)
        .await?;
    sqlx::query("INSERT INTO album_variants VALUES(?,'id',?,?)").bind(hash).bind(&stamp)
        .bind(json!([{"hash":hash,"index":0,"format":"opus","rate":160,"bytes":200000,"original":false}]).to_string()).execute(&db).await?;
    sqlx::query("INSERT INTO track_waveform VALUES('id',?,?)")
        .bind(&stamp)
        .bind(vec![3u8; 384])
        .execute(&db)
        .await?;
    assert!(fill(&db, hash).await?);
    assert!(!fill(&db, hash).await?);
    let updated: Vec<u8> = sqlx::query_scalar("SELECT metainfo FROM album_metainfo")
        .fetch_one(&db)
        .await?;
    assert!(updated.starts_with(b"d5:SideB"));
    assert_eq!(
        Client::verified_v2_metainfo(&uri, &updated)?,
        Client::verified_v2_metainfo(&uri, &raw)?
    );
    let text = String::from_utf8_lossy(&updated);
    assert!(text.contains("10250") && text.contains("[3,3,3") && !text.contains("secret"));
    Ok(())
}
