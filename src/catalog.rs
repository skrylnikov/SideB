use super::*;
use std::path::Path;

mod media;
mod scanner;
mod tags;

#[cfg(test)]
pub(crate) use media::trim_to;
pub(crate) use media::{media, serve_audio, trim_cache};
pub(crate) use scanner::{file_stamp, refresh_imports, retain_sources, scan};
use tags::infer_path;
pub(crate) use tags::{group_artist, inspect};

pub async fn init(db: &SqlitePool) -> anyhow::Result<()> {
    sqlx::raw_sql(include_str!("schema.sql"))
        .execute(db)
        .await?;
    let mut tx = db.begin_with("BEGIN IMMEDIATE").await?;
    if !sqlx::query_scalar::<_, bool>(
        "SELECT EXISTS(SELECT 1 FROM pragma_table_info('album_checks') WHERE name='details')",
    )
    .fetch_one(&mut *tx)
    .await?
    {
        sqlx::query("ALTER TABLE album_checks ADD COLUMN details TEXT")
            .execute(&mut *tx)
            .await?;
        let rows = sqlx::query_as::<_, (String, String)>("SELECT id,tags FROM files")
            .fetch_all(&mut *tx)
            .await?;
        for (id, raw) in rows {
            let mut tags: Value = serde_json::from_str(&raw)?;
            if group_artist(&mut tags) {
                sqlx::query("UPDATE files SET tags=? WHERE id=?")
                    .bind(tags.to_string())
                    .bind(id)
                    .execute(&mut *tx)
                    .await?;
            }
        }
        credits_changed(&mut tx).await?;
    }
    // Unchanged files are skipped by scans, including completed downloads.
    let rows = sqlx::query_as::<_, (String, String, String)>(
        "SELECT id,path,tags FROM files WHERE tags->>'album'='' OR tags->>'artist'=''
         OR (tags->>'pathSources' IS NULL AND (tags->>'titleFromFilename'=1 OR tags->>'track'=''))",
    )
    .fetch_all(&mut *tx)
    .await?;
    for (id, path, raw) in rows {
        let mut tags: Value = serde_json::from_str(&raw)?;
        let before = tags.clone();
        infer_path(Path::new(&path), &mut tags);
        if tags != before {
            group_artist(&mut tags);
            sqlx::query("UPDATE files SET tags=? WHERE id=?")
                .bind(tags.to_string())
                .bind(id)
                .execute(&mut *tx)
                .await?;
        }
    }
    tx.commit().await?;
    #[cfg(unix)]
    crate::albums::resume::init(db).await?;
    if !sqlx::query_scalar::<_, bool>(
        "SELECT EXISTS(SELECT 1 FROM pragma_table_info('saved_recordings') WHERE name='economy')",
    )
    .fetch_one(db)
    .await?
    {
        sqlx::query("ALTER TABLE saved_recordings ADD COLUMN economy INTEGER NOT NULL DEFAULT 0")
            .execute(db)
            .await?;
    }
    for column in ["format", "quality"] {
        if !sqlx::query_scalar::<_, bool>(&format!(
            "SELECT EXISTS(SELECT 1 FROM pragma_table_info('jobs') WHERE name='{column}')"
        ))
        .fetch_one(db)
        .await?
        {
            sqlx::query(&format!(
                "ALTER TABLE jobs ADD COLUMN {column} TEXT NOT NULL DEFAULT ''"
            ))
            .execute(db)
            .await?;
        }
    }
    if sqlx::query_scalar::<_, bool>(
        "SELECT instr(sql,'AND 256)')>0 OR instr(sql,'AND 2048)')>0 FROM sqlite_master WHERE name='mesh_volunteer'",
    )
    .fetch_one(db)
    .await?
    {
        let mut tx = db.begin().await?;
        sqlx::raw_sql("ALTER TABLE mesh_volunteer RENAME TO mesh_volunteer_previous;
        CREATE TABLE mesh_volunteer(id INTEGER PRIMARY KEY CHECK(id=1),enabled INTEGER NOT NULL DEFAULT 0 CHECK(enabled IN (0,1)),quota_mib INTEGER NOT NULL DEFAULT 16 CHECK(quota_mib BETWEEN 1 AND 1048576),revision INTEGER NOT NULL DEFAULT 0);
        INSERT INTO mesh_volunteer SELECT * FROM mesh_volunteer_previous;
        DROP TABLE mesh_volunteer_previous;").execute(&mut *tx).await?;
        tx.commit().await?;
    }
    Ok(())
}

#[derive(serde::Deserialize, Default)]
pub struct Since {
    torrents: Option<bool>,
    version: Option<i64>,
    profiles: Option<i64>,
}
pub(super) fn folder_art(path: &Path) -> Option<PathBuf> {
    let parent = cue::source(path).parent()?;
    [
        "cover.jpg",
        "folder.jpg",
        "front.jpg",
        "cover.png",
        "folder.png",
        "front.png",
        "cover.jpeg",
        "poster.jpg",
    ]
    .iter()
    .map(|name| parent.join(name))
    .find(|p| {
        p.symlink_metadata()
            .is_ok_and(|m| m.is_file() && m.len() > 0 && m.len() < 16 * 1024 * 1024)
            && p.canonicalize().as_ref().ok() == Some(p)
    })
}

pub(super) async fn credits_changed(db: &mut sqlx::SqliteConnection) -> anyhow::Result<()> {
    sqlx::query("UPDATE recording_state SET version=version+1")
        .execute(&mut *db)
        .await?;
    sqlx::query("UPDATE catalog_state SET version=version+1")
        .execute(db)
        .await?;
    Ok(())
}

pub async fn list(State(s): State<App>, Query(since): Query<Since>) -> Result<Json<Value>> {
    catalog_response(s, since, false).await
}

pub async fn desktop(State(s): State<App>, Query(since): Query<Since>) -> Result<Json<Value>> {
    catalog_response(s, since, true).await
}

async fn catalog_response(s: App, since: Since, local: bool) -> Result<Json<Value>> {
    let (version, recordings_version) = sqlx::query_as::<_, (i64, i64)>(
        "SELECT version,(SELECT version FROM recording_state) FROM catalog_state",
    )
    .fetch_one(&s.db)
    .await?;
    let index = audio_index::status(&s).await;
    // Artist lookups must not invalidate the entire track list.
    let mut profiles = Vec::new();
    if let Some(after) = since.profiles {
        for (revision,artist,raw) in sqlx::query_as::<_,(i64,String,String)>(
            "SELECT id,artist,profile FROM artist_profiles WHERE id>? AND profile IS NOT NULL ORDER BY id"
        ).bind(after).fetch_all(&s.db).await? {
            profiles.push(json!({"revision":revision,"artist":artist,"info":serde_json::from_str::<Value>(&raw)?}));
        }
    }
    if Some(version) == since.version {
        return Ok(Json(
            json!({"version":version,"recordingsVersion":recordings_version,"profiles":profiles,"index":index,"scan":*s.scan.lock().await}),
        ));
    }

    let rows=sqlx::query_as::<_,(String,String,String,bool,Option<String>,String,Option<i64>,Option<String>,Option<i64>,Option<String>,String,Option<String>,Option<String>)>(
        "SELECT id,path,f.playback,EXISTS(SELECT 1 FROM release_art WHERE release=json_extract(metadata,'$.release') AND jpeg IS NOT NULL),a.status,f.album_key,c.hue,c.state,(SELECT added FROM library_additions WHERE file_id=f.id),
         f.original_album,f.edition,f.album_credit,a.details
         FROM player_tracks f LEFT JOIN cover_colors c ON c.file_id=f.id AND c.stamp=f.stamp LEFT JOIN album_checks a ON a.album_key=f.album_key")
        .fetch_all(&s.db).await?;
    let mut aliases = std::collections::HashMap::<String, Vec<String>>::new();
    for (leader, file) in sqlx::query_as::<_, (String, String)>(
        "SELECT leader,file_id FROM copy_links WHERE file_id<>leader",
    )
    .fetch_all(&s.db)
    .await?
    {
        aliases.entry(leader).or_default().push(file);
    }
    let mut variants = std::collections::HashMap::new();
    if since.torrents == Some(true) {
        variants.extend(
            sqlx::query_as::<_, (String, String)>(
                "SELECT a.track,a.variants FROM album_variants a JOIN album_seeds USING(hash)
             JOIN files f ON f.id=a.track AND f.stamp=a.stamp WHERE ready=1 AND f.available=1",
            )
            .fetch_all(&s.db)
            .await?,
        );
    }
    let mut tracks = Vec::new();
    let mut dirs = std::collections::HashMap::new();
    let mut reviewed = std::collections::HashSet::new();
    for (
        id,
        path,
        t,
        remote,
        status,
        album_key,
        hue,
        state,
        added,
        original_album,
        edition,
        credit,
        details,
    ) in rows
    {
        let mut item: Value = serde_json::from_str(&t)?;
        if local && cue::source(Path::new(&path)) == Path::new(&path) {
            item["localFile"] = json!(path);
        }
        if item["cover"] != true {
            let path = Path::new(&path);
            let local = *dirs
                .entry(path.parent().map(Path::to_owned))
                .or_insert_with(|| folder_art(path).is_some());
            item["cover"] = json!(local || remote);
        }
        if let Some(original) = original_album {
            item["originalAlbum"] = json!(original);
        }
        if let Some(raw) = variants.remove(&id) {
            item["variants"] = serde_json::from_str(&raw)?;
        }
        item["added"] = json!(added);
        item["coverHue"] = json!(hue);
        item["coverState"] = json!(state);
        item["albumKey"] = json!(edition);
        if let Some(ids) = aliases.remove(&id) {
            item["aliases"] = json!(ids);
        }
        item["groupArtist"] = json!(credit);
        // The review page reads one set of suggestions per album.
        if let Some(details) = details
            && item["release"].as_str().unwrap_or_default().is_empty()
            && reviewed.insert(album_key)
        {
            item["checkDetails"] = serde_json::from_str(&details)?;
        }
        item["check"] = json!(status);
        item["id"] = json!(id);
        tracks.push(item);
    }
    let mut tx = s.db.begin().await?;
    artists::resolve(&mut tx, &mut tracks).await?;
    let mut portraits = serde_json::Map::new();
    for (key, hash, raw, approved, ready) in
        sqlx::query_as::<_, (String, String, String, bool, bool)>(
            "SELECT artist,hash,manifest,approved,ready FROM artist_seeds",
        )
        .fetch_all(&mut *tx)
        .await?
    {
        let profile: Value = serde_json::from_str(&raw)?;
        portraits.insert(
            key,
            json!({"hash":hash,"profile":profile,"approved":approved,"ready":ready}),
        );
    }
    tx.commit().await?;
    Ok(Json(
        json!({"version":version,"recordingsVersion":recordings_version,"tracks":tracks,"portraits":portraits,"profiles":profiles,"index":index,"scan":*s.scan.lock().await}),
    ))
}

pub(super) fn metadata_fields(fields: &Value) -> Value {
    let mut patch = json!({});
    for key in [
        "title",
        "artist",
        "album",
        "albumArtist",
        "artistIds",
        "albumArtistIds",
        "date",
        "genre",
        "releaseGroup",
        "disc",
        "track",
        "recording",
        "release",
    ] {
        if let Some(v) = fields[key].as_str() {
            patch[key] = json!(v.trim())
        }
    }
    if let Ok(credits) = serde_json::from_value::<Vec<sideb_sdk::Credit>>(fields["credits"].clone())
    {
        patch["credits"] = json!(credits);
    }
    patch
}
pub async fn batch(State(s): State<App>, Json(items): Json<Vec<Value>>) -> Result<StatusCode> {
    if items.is_empty() || items.len() > 1000 {
        return Ok(StatusCode::BAD_REQUEST);
    }
    let mut tx = s.db.begin_with("BEGIN IMMEDIATE").await?;
    for item in items {
        let fields = metadata_fields(&item);
        if ["title", "recording", "release"]
            .iter()
            .any(|k| fields[*k].as_str().is_none_or(str::is_empty))
        {
            return Ok(StatusCode::BAD_REQUEST);
        }
        let provider = fields["release"]
            .as_str()
            .and_then(|v| v.split_once(':'))
            .map(|pair| pair.0)
            .filter(|s| matches!(*s, "itunes" | "deezer" | "lastfm"))
            .unwrap_or("musicbrainz");
        let (Some(id), Some(revision)) = (item["id"].as_str(), item["revision"].as_i64()) else {
            return Ok(StatusCode::BAD_REQUEST);
        };
        if metadata::write(&mut tx, id, Some(revision), provider, &fields).await?
            != StatusCode::NO_CONTENT
        {
            return Ok(StatusCode::CONFLICT);
        }
    }
    tx.commit().await?;
    s.mesh.wake.notify_one();
    Ok(StatusCode::NO_CONTENT)
}
