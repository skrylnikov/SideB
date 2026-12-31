//! A library position can have several physical sources. Only the presentation
//! and playback layer follows these links. Scans and seed approvals keep file IDs.
#[cfg(unix)]
pub mod compact;
use super::*;
use sha2::{Digest, Sha256};
use std::{
    collections::{BTreeMap, HashMap, HashSet},
    io::Read,
    path::Path,
    time::Duration,
};

struct Track {
    id: String,
    path: PathBuf,
    stamp: String,
    edition: String,
    meta: Value,
    proof: String,
    slot: u32,
}
impl Track {
    fn field(&self, k: &str) -> &str {
        self.meta[k].as_str().unwrap_or_default()
    }
    fn seconds(&self) -> f64 {
        self.meta["duration"].as_f64().unwrap_or_default()
    }
}
fn number(v: &Value) -> Option<u16> {
    v.as_str()?
        .split('/')
        .next()?
        .trim()
        .parse()
        .ok()
        .filter(|n| *n > 0)
}
fn label(v: &str) -> String {
    artists::key(v).trim_start_matches('#').to_owned()
}

// A FLAC STREAMINFO checksum describes the decoded samples, excluding tags.
// Never use a whole-image checksum as evidence for one CUE chapter.
fn proof(path: &Path, stamp: &str, compare_bytes: bool) -> anyhow::Result<String> {
    anyhow::ensure!(cue::source(path) == path && path.canonicalize()? == path);
    let mut f = std::fs::File::open(path)?;
    anyhow::ensure!(catalog::file_stamp(&f.metadata()?)? == stamp);
    let mut header = [0u8; 42];
    f.read_exact(&mut header)?;
    let result = if &header[..4] == b"fLaC"
        && header[4] & 127 == 0
        && header[5..8] == [0, 0, 34]
        && header[26..].iter().any(|b| *b != 0)
    {
        format!("pcm:{}", hex::encode(&header[18..]))
    } else if compare_bytes {
        let mut h = Sha256::new();
        h.update(header);
        std::io::copy(&mut f, &mut h)?;
        format!("file:{}", hex::encode(h.finalize()))
    } else {
        return Ok(String::new());
    };
    anyhow::ensure!(catalog::file_stamp(&f.metadata()?)? == stamp);
    Ok(result)
}

type Folder = Vec<Track>;
async fn index(s: &Server, version: i64) -> anyhow::Result<bool> {
    let rows = sqlx::query_as::<
        _,
        (
            String,
            String,
            String,
            String,
            String,
            String,
            Option<String>,
        ),
    >(
        "SELECT id,path,f.stamp,edition,coalesce(album_credit,''),metadata,p.proof
         FROM album_editions f LEFT JOIN copy_proofs p ON f.id=p.file_id AND p.stamp=f.stamp
         WHERE trim(metadata->>'album')<>'' AND trim(metadata->>'track')<>'' ORDER BY path",
    )
    .fetch_all(&s.db)
    .await?;
    let mut albums: BTreeMap<_, BTreeMap<PathBuf, Folder>> = BTreeMap::new();
    for (id, path, stamp, edition, credit, raw, cached) in rows {
        let meta: Value = serde_json::from_str(&raw)?;
        let Some(n) = number(&meta["track"]) else {
            continue;
        };
        let artist = label(&credit);
        let album = label(meta["album"].as_str().unwrap_or_default());
        if artist.is_empty() || album.is_empty() {
            continue;
        }
        let slot = u32::from(number(&meta["disc"]).unwrap_or(1)) * 65536 + u32::from(n);
        let path = PathBuf::from(path);
        let Some(dir) = path.parent() else { continue };
        albums
            .entry((artist, album))
            .or_default()
            .entry(dir.to_owned())
            .or_default()
            .push(Track {
                id,
                path,
                stamp,
                edition,
                meta,
                slot,
                proof: cached.unwrap_or_default(),
            });
    }
    let different: HashSet<_> = sqlx::query_as::<_, (String, String)>(
        "SELECT a,b FROM recording_matches WHERE equivalent=0",
    )
    .fetch_all(&s.db)
    .await?
    .into_iter()
    .collect();
    // A disconnected folder must not reset a split or orphan playlist IDs
    // just because two other copies are still online.
    let incomplete: HashMap<_, _> = sqlx::query_as::<_, (String, String)>(
        "SELECT file_id,cluster FROM copy_members WHERE cluster IN
         (SELECT cluster FROM copy_members JOIN files ON files.id=file_id WHERE available=0)",
    )
    .fetch_all(&s.db)
    .await?
    .into_iter()
    .collect();
    let mut output = vec![];
    let mut cache = vec![];
    for folders in albums.into_values().filter(|g| g.len() > 1) {
        let mut sources: Vec<_> = folders.into_values().collect();
        let mut slots = HashSet::new();
        let mut overlap = false;
        for g in &mut sources {
            g.sort_by_key(|t| t.slot);
            for t in g {
                overlap |= !slots.insert(t.slot);
            }
        }
        if !overlap
            || sources
                .iter()
                .any(|g| g.windows(2).any(|p| p[0].slot == p[1].slot))
        {
            continue;
        }
        sources.sort_by_key(|g| {
            (
                std::cmp::Reverse(g.len()),
                g[0].path.starts_with(&s.downloads),
                g[0].field("release").is_empty(),
            )
        });
        let mut sizes = HashMap::new();
        for t in sources.iter().flatten() {
            *sizes
                .entry((t.slot, t.stamp.split('-').nth(1).unwrap_or("").to_owned()))
                .or_insert(0) += 1;
        }
        for t in sources.iter_mut().flatten() {
            if !t.proof.is_empty() || cue::source(&t.path) != t.path {
                continue;
            }
            let compare = sizes
                .get(&(t.slot, t.stamp.split('-').nth(1).unwrap_or("").to_owned()))
                .is_some_and(|n| *n > 1);
            if !compare && t.field("format") != "flac" {
                continue;
            }
            let path = t.path.clone();
            let stamp = t.stamp.clone();
            if let Ok(hash) =
                tokio::task::spawn_blocking(move || proof(&path, &stamp, compare)).await?
                && !hash.is_empty()
            {
                t.proof = hash;
                cache.push(json!([t.id, t.stamp, t.proof]));
            }
        }
        let base = &sources[0];
        let mut exact = true;
        let mut compatible = true;
        let mut related = false;
        let mut hash = Sha256::new();
        let mut releases = HashSet::new();
        let mut years = HashSet::new();
        let mut positions: HashMap<u32, Vec<&Track>> = HashMap::new();
        for t in sources.iter().flatten() {
            hash.update(
                json!([
                    t.id,
                    if t.proof.is_empty() {
                        &t.stamp
                    } else {
                        &t.proof
                    },
                    t.slot
                ])
                .to_string(),
            );
            if !t.field("release").is_empty() {
                releases.insert(t.field("release"));
            }
            if let Some(y) = t.field("date").get(..4) {
                years.insert(y);
            }
            let peers = positions.entry(t.slot).or_default();
            for p in peers.iter() {
                let same = !p.proof.is_empty() && p.proof == t.proof;
                let title = label(p.field("title"));
                let similar = !title.is_empty()
                    && title == label(t.field("title"))
                    && t.seconds() > 0.
                    && (p.seconds() - t.seconds()).abs() <= 2.;
                related |= same || similar;
                exact &= same;
                compatible &= (same || similar)
                    && !different.contains(&(p.id.clone(), t.id.clone()))
                    && !different.contains(&(t.id.clone(), p.id.clone()))
                    && (p.field("recording").is_empty()
                        || t.field("recording").is_empty()
                        || p.field("recording") == t.field("recording"));
            }
            peers.push(t);
        }
        if !related {
            continue;
        }
        compatible &= releases.len() <= 1 && years.len() <= 1 && positions.len() == base.len();
        exact &= compatible;
        if compatible
            && let Some(old) = incomplete.get(&base[0].id)
            && sources
                .iter()
                .flatten()
                .all(|t| incomplete.get(&t.id) == Some(old))
        {
            continue;
        }
        let cluster = hex::encode(hash.finalize());
        for (priority, g) in sources.iter().enumerate() {
            for t in g {
                output.push(json!([
                    t.id,
                    cluster,
                    g[0].id,
                    t.slot,
                    priority,
                    base[0].edition,
                    exact,
                    compatible,
                    t.stamp
                ]));
            }
        }
    }
    let mut tx = s.db.begin_with("BEGIN IMMEDIATE").await?;
    sqlx::query(
        "INSERT OR REPLACE INTO copy_proofs SELECT value->>0,value->>1,value->>2 FROM json_each(?)",
    )
    .bind(json!(cache).to_string())
    .execute(&mut *tx)
    .await?;
    if sqlx::query_scalar::<_, i64>("SELECT version FROM recording_state")
        .fetch_one(&mut *tx)
        .await?
        != version
    {
        tx.commit().await?;
        return Ok(false);
    }
    // Retain unavailable siblings for old playlists and a returning mount.
    sqlx::query("DELETE FROM copy_members WHERE cluster NOT IN
        (SELECT cluster FROM copy_members JOIN files ON files.id=file_id WHERE available=0)
        OR cluster IN (SELECT cluster FROM copy_members WHERE file_id IN (SELECT value->>0 FROM json_each(?)))")
        .bind(json!(output).to_string()).execute(&mut *tx).await?;
    sqlx::query("INSERT INTO copy_members SELECT value->>0,value->>1,value->>2,value->>3,value->>4,value->>5,value->>6,value->>7,value->>8 FROM json_each(?)")
        .bind(json!(output).to_string()).execute(&mut *tx).await?;
    catalog::credits_changed(&mut tx).await?;
    sqlx::query("UPDATE listener SET version=version+1")
        .execute(&mut *tx)
        .await?;
    tx.commit().await?;
    Ok(true)
}

pub async fn worker(s: App) {
    let mut previous = None;
    loop {
        let check = async {
            let version = sqlx::query_scalar::<_, i64>("SELECT version FROM recording_state")
                .fetch_one(&s.db)
                .await?;
            let scanning = *s.scan.lock().await == "running";
            if previous != Some(version) && !scanning && index(&s, version).await? {
                previous = Some(version + 1);
            }
            Ok::<_, anyhow::Error>(())
        }
        .await;
        if let Err(e) = check {
            eprintln!("Copies: {e:#}");
        }
        tokio::time::sleep(Duration::from_secs(5)).await;
    }
}

pub async fn list(State(s): State<App>) -> Result<Json<Value>> {
    let rows = sqlx::query_as::<
        _,
        (
            String,
            String,
            String,
            bool,
            bool,
            bool,
            i64,
            String,
            String,
        ),
    >(
        "SELECT cluster,folder,c.file_id,exact,compatible,merged,priority,path,metadata
         FROM copy_links c JOIN catalog_files f ON c.file_id=f.id
         ORDER BY cluster,priority,slot",
    )
    .fetch_all(&s.db)
    .await?;
    let mut groups = Vec::<Value>::new();
    for (cluster, folder, id, exact, compatible, merged, priority, path, raw) in rows {
        let t: Value = serde_json::from_str(&raw)?;
        if groups.last().is_none_or(|g| g["id"] != cluster) {
            groups.push(
                json!({"id":cluster,"compact":cfg!(unix),"exact":exact,"compatible":compatible,"merged":merged,
                "album":t["album"],"artist":artists::album_artist(&t),"sources":[]}),
            );
        }
        let sources = groups.last_mut().unwrap()["sources"]
            .as_array_mut()
            .unwrap();
        if sources.last().is_none_or(|g| g["id"] != folder) {
            sources.push(json!({"id":folder,"download":Path::new(&path).starts_with(&s.downloads),
                "number":priority+1,"date":t["date"],"release":t["release"],"format":t["format"],"tracks":[]}));
        }
        sources.last_mut().unwrap()["tracks"]
            .as_array_mut()
            .unwrap()
            .push(json!({"id":id,"title":t["title"],"track":t["track"],"duration":t["duration"]}));
    }
    let choices: HashMap<_, _> =
        sqlx::query_as::<_, (String, Option<String>)>("SELECT cluster,preferred FROM copy_choices")
            .fetch_all(&s.db)
            .await?
            .into_iter()
            .collect();
    let pairs = mesh::matching_pairs(&s).await;
    for g in &mut groups {
        let sources = g["sources"].as_array().unwrap();
        let base = sources[0]["tracks"].as_array().unwrap();
        let hits = sources
            .iter()
            .skip(1)
            .flat_map(|src| src["tracks"].as_array().unwrap())
            .filter(|t| {
                let b = t["id"].as_str().unwrap();
                base.iter().any(|p| {
                    let a = p["id"].as_str().unwrap();
                    pairs.contains(&(a.min(b).to_owned(), a.max(b).to_owned()))
                })
            })
            .count();
        if g["merged"] == true {
            g["preferred"] = json!(
                choices
                    .get(g["id"].as_str().unwrap())
                    .and_then(|v| v.as_ref())
                    .filter(|id| sources.iter().any(|src| src["id"] == id.as_str()))
                    .map(|v| json!(v))
                    .unwrap_or_else(|| g["sources"][0]["id"].clone())
            );
        }
        g["matches"] = json!(hits);
    }
    groups.retain(|g| g["sources"].as_array().unwrap().len() > 1);
    Ok(Json(Value::Array(groups)))
}

#[derive(serde::Deserialize)]
pub struct Choice {
    cluster: String,
    preferred: Option<String>,
    split: bool,
}

pub async fn choose(State(s): State<App>, Json(data): Json<Choice>) -> Result<Response> {
    let mut tx = s.db.begin_with("BEGIN IMMEDIATE").await?;
    let valid=sqlx::query_scalar::<_,bool>("SELECT EXISTS(SELECT 1 FROM copy_members m JOIN files f ON f.id=m.file_id WHERE cluster=? AND f.available AND (? OR (compatible AND folder=?)))")
        .bind(&data.cluster).bind(data.split).bind(&data.preferred).fetch_one(&mut *tx).await?;
    if !valid || data.split == data.preferred.is_some() {
        return Ok((
            StatusCode::CONFLICT,
            "Состав альбома изменился или версии несовместимы",
        )
            .into_response());
    }
    sqlx::query("INSERT OR REPLACE INTO copy_choices VALUES(?,?)")
        .bind(data.cluster)
        .bind(data.preferred)
        .execute(&mut *tx)
        .await?;
    for table in ["catalog_state", "listener", "recording_state"] {
        sqlx::query(&format!("UPDATE {table} SET version=version+1"))
            .execute(&mut *tx)
            .await?;
    }
    tx.commit().await?;
    Ok(StatusCode::NO_CONTENT.into_response())
}

pub async fn playable(db: &SqlitePool, id: String) -> anyhow::Result<String> {
    if !sqlx::query_scalar::<_, bool>("SELECT EXISTS(SELECT 1 FROM copy_members WHERE file_id=?)")
        .bind(&id)
        .fetch_one(db)
        .await?
    {
        return Ok(id);
    }
    let rows = sqlx::query_as::<_, (String, String, String)>(
        "SELECT m.file_id,f.path,m.stamp FROM copy_links m JOIN files f ON f.id=m.file_id
         WHERE leader=(SELECT leader FROM copy_links WHERE file_id=? AND merged=1) AND m.available=1
         ORDER BY m.file_id=? DESC,m.file_id=leader DESC,priority",
    )
    .bind(&id)
    .bind(&id)
    .fetch_all(db)
    .await?;
    if rows.is_empty() {
        return Ok(id);
    }
    for (file, path, stamp) in rows {
        let ready = tokio::task::spawn_blocking(move || {
            let path = Path::new(&path);
            cue::current(path, &stamp) && std::fs::File::open(cue::source(path)).is_ok()
        });
        if matches!(
            tokio::time::timeout(Duration::from_secs(2), ready).await,
            Ok(Ok(true))
        ) {
            return Ok(file);
        }
    }
    anyhow::bail!("no current copy available")
}

#[cfg(test)]
mod tests {
    use super::*;
    async fn add(
        s: &Server,
        root: &Path,
        id: &str,
        n: u8,
        sample: u8,
        release: &str,
    ) -> anyhow::Result<PathBuf> {
        let file = root.join(format!("{id}.flac"));
        std::fs::create_dir_all(root)?;
        let mut bytes = [sample; 64];
        bytes[..8].copy_from_slice(b"fLaC\x00\x00\x00\x22");
        std::fs::write(&file, bytes)?;
        let tags = json!({"album":"Album","artist":"Band","albumArtist":"","title":format!("Song {n}"),"track":n.to_string(),"format":"flac","duration":180.0,"release":release,"cover":false});
        sqlx::query("INSERT INTO files(id,path,stamp,tags) VALUES(?,?,?,?)")
            .bind(id)
            .bind(file.to_str().unwrap())
            .bind(catalog::file_stamp(&file.metadata()?)?)
            .bind(tags.to_string())
            .execute(&s.db)
            .await?;
        Ok(file)
    }
    async fn refresh(s: &Server) -> anyhow::Result<()> {
        let version = sqlx::query_scalar("SELECT version FROM recording_state")
            .fetch_one(&s.db)
            .await?;
        assert!(index(s, version).await?);
        Ok(())
    }
    #[tokio::test]
    async fn triple_copies_partial_album_and_failover() -> anyhow::Result<()> {
        let tmp = tempfile::tempdir()?;
        let root = tmp.path().canonicalize()?;
        let s = jobs::test_app(&root, vec![root.join("music")]).await?;
        let first = add(&s, &root.join("music"), "a", 1, 1, "mb").await?;
        add(&s, &root.join("music"), "b", 2, 2, "mb").await?;
        add(&s, &s.downloads.join("x"), "c", 1, 1, "").await?;
        add(&s, &s.downloads.join("x"), "d", 2, 2, "").await?;
        add(&s, &s.downloads.join("y"), "e", 1, 1, "").await?;
        refresh(&s).await?;
        let read = || {
            sqlx::query_as::<_, (i64, i64)>(
                "SELECT count(*),count(DISTINCT edition) FROM library_editions",
            )
            .fetch_one(&s.db)
        };
        assert_eq!(read().await?, (2, 1));
        let Json(groups) = list(State(s.clone())).await.unwrap();
        assert_eq!(groups[0]["sources"].as_array().unwrap().len(), 3);
        assert_eq!(groups[0]["preferred"], "a");
        let Json(res) = catalog::list(State(s.clone()), Query(Default::default()))
            .await
            .unwrap();
        assert_eq!(res["tracks"].as_array().unwrap().len(), 2);
        let a = res["tracks"]
            .as_array()
            .unwrap()
            .iter()
            .find(|t| t["id"] == "a")
            .unwrap();
        assert_eq!(a["aliases"].as_array().unwrap().len(), 2);
        sqlx::query("UPDATE listener SET state=?")
            .bind(json!({"taste":{"e":{"liked":true,"plays":2},"a":{"plays":1}}}).to_string())
            .execute(&s.db)
            .await?;
        let Json(state) =
            listener::read(State(s.clone()), Query(serde_json::from_value(json!({}))?))
                .await
                .unwrap();
        assert_eq!(state["profile"]["taste"]["a"]["liked"], true);
        assert_eq!(state["profile"]["taste"]["a"]["plays"], 3);
        let change = |id: Option<&str>| {
            choose(
                State(s.clone()),
                Json(Choice {
                    cluster: groups[0]["id"].as_str().unwrap().into(),
                    preferred: id.map(str::to_string),
                    split: id.is_none(),
                }),
            )
        };
        assert_eq!(
            change(Some("foreign")).await.unwrap().status(),
            StatusCode::CONFLICT
        );
        assert_eq!(change(None).await.unwrap().status(), StatusCode::NO_CONTENT);
        assert_eq!(read().await?, (5, 3));
        refresh(&s).await?;
        assert_eq!(read().await?, (5, 3));
        assert_eq!(
            change(Some("e")).await.unwrap().status(),
            StatusCode::NO_CONTENT
        );
        assert_eq!(read().await?, (2, 1));
        assert_eq!(
            sqlx::query_scalar::<_, String>("SELECT leader FROM copy_links WHERE file_id='a'")
                .fetch_one(&s.db)
                .await?,
            "e"
        );
        assert_eq!(
            change(Some("a")).await.unwrap().status(),
            StatusCode::NO_CONTENT
        );
        std::fs::remove_file(first)?;
        assert_eq!(playable(&s.db, "a".into()).await?, "c");
        sqlx::query("UPDATE files SET available=0 WHERE id IN ('a','b')")
            .execute(&s.db)
            .await?;
        refresh(&s).await?;
        assert_eq!(read().await?, (2, 1));
        assert_eq!(playable(&s.db, "a".into()).await?, "c");
        let Json(remaining) = list(State(s.clone())).await.unwrap();
        assert_eq!(remaining[0]["id"], groups[0]["id"]);
        assert_eq!(remaining[0]["preferred"], "c");
        let req = Request::builder()
            .header("range", "bytes=0-3")
            .body(axum::body::Body::empty())?;
        let response = catalog::media(State(s.clone()), AxPath(("a".into(), "audio".into())), req)
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::PARTIAL_CONTENT);
        assert_eq!(
            &axum::body::to_bytes(response.into_body(), 4).await?[..],
            b"fLaC"
        );
        sqlx::query("UPDATE files SET available=1 WHERE id IN ('a','b')")
            .execute(&s.db)
            .await?;
        sqlx::query("UPDATE files SET stamp='updated' WHERE id='e'")
            .execute(&s.db)
            .await?;
        assert_eq!(read().await?.0, 5);
        assert_eq!(
            change(Some("e")).await.unwrap().status(),
            StatusCode::CONFLICT
        );
        Ok(())
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn compact_requires_confirmation_exact_bytes_and_no_publication() -> anyhow::Result<()> {
        use std::os::unix::fs::MetadataExt;
        let tmp = tempfile::tempdir()?;
        let root = tmp.path().canonicalize()?;
        let s = jobs::test_app(&root, vec![]).await?;
        let mut paths = Vec::new();
        for n in 1..=2 {
            let job = format!("{n:040x}");
            sqlx::query("INSERT INTO jobs(id,source,status) VALUES(?,?,'done')")
                .bind(&job)
                .bind(&job)
                .execute(&s.db)
                .await?;
            for track in 1..=3 {
                let path = add(
                    &s,
                    &s.downloads.join(&job),
                    &format!("t{n}{track}"),
                    track,
                    track,
                    "",
                )
                .await?;
                paths.push(path);
            }
        }
        sqlx::query(r#"INSERT INTO album_seeds(hash,members) VALUES('seed','[["t22","stamp"]]')"#)
            .execute(&s.db)
            .await?;
        let mut modified = std::fs::read(&paths[5])?;
        modified[60] = 5;
        std::fs::write(&paths[5], modified)?;
        sqlx::query("UPDATE files SET stamp=? WHERE id='t23'")
            .bind(catalog::file_stamp(&paths[5].metadata()?)?)
            .execute(&s.db)
            .await?;
        refresh(&s).await?;
        let Json(groups) = list(State(s.clone())).await.unwrap();
        let run = |confirmed| {
            compact::compact(
                State(s.clone()),
                Json(
                    serde_json::from_value(
                        json!({"cluster":groups[0]["id"],"confirmed":confirmed}),
                    )
                    .unwrap(),
                ),
            )
        };
        assert_eq!(run(false).await.unwrap().status(), StatusCode::FORBIDDEN);
        let same =
            |i: usize| paths[i].metadata().unwrap().ino() == paths[i + 3].metadata().unwrap().ino();
        assert!(!same(0));
        assert_eq!(run(true).await.unwrap().status(), StatusCode::OK);
        assert!(same(0) && !same(1) && !same(2));
        refresh(&s).await?;
        assert_eq!(
            sqlx::query_scalar::<_, i64>("SELECT count(*) FROM library_editions")
                .fetch_one(&s.db)
                .await?,
            3
        );
        Ok(())
    }

    #[tokio::test]
    async fn conflicts_and_similar_titles_stay_separate() -> anyhow::Result<()> {
        let tmp = tempfile::tempdir()?;
        let root = tmp.path().canonicalize()?;
        let s = jobs::test_app(&root, vec![]).await?;
        add(&s, &root.join("a"), "a", 1, 1, "one").await?;
        add(&s, &root.join("b"), "b", 1, 1, "two").await?;
        refresh(&s).await?;
        let Json(groups) = list(State(s.clone())).await.unwrap();
        assert_eq!(groups[0]["compatible"], false);
        sqlx::query("UPDATE files SET tags=json_set(tags,'$.release','') WHERE id='b'")
            .execute(&s.db)
            .await?;
        add(&s, &root.join("c"), "c", 1, 2, "").await?;
        refresh(&s).await?;
        let Json(groups) = list(State(s.clone())).await.unwrap();
        assert_eq!(groups[0]["compatible"], true);
        assert_eq!(groups[0]["merged"], false);
        assert_eq!(
            sqlx::query_scalar::<_, i64>("SELECT count(*) FROM library_editions")
                .fetch_one(&s.db)
                .await?,
            3
        );
        Ok(())
    }
}
