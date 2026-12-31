use anyhow::{Context, Result};
use duckdb::{Connection, params_from_iter};
use serde_json::{Value, json};
use siftmesh::mesh::bridge::TrackQuery;
use std::{
    path::Path,
    sync::{Arc, Mutex},
};

pub type Db = Arc<Mutex<Connection>>;

pub fn open(dir: &Path) -> Result<Db> {
    let db = Connection::open_in_memory()?;
    db.execute_batch("SET threads=2; SET memory_limit='512MB'; SET parquet_metadata_cache=true;")?;
    let root = dir.canonicalize()?;
    let root = root
        .to_str()
        .context("invalid Embeat path")?
        .replace('\'', "''");
    for i in 0..3 {
        for table in ["index", "tracks"] {
            db.execute_batch(&format!(
                "CREATE VIEW {table}{i} AS SELECT * FROM read_parquet('{root}/{table}-{i}.parquet')"
            ))?;
        }
    }
    Ok(Arc::new(Mutex::new(db)))
}

pub async fn lookup(db: Db, track: TrackQuery) -> Result<Option<Value>> {
    tokio::task::spawn_blocking(move || {
        let conn = db
            .lock()
            .map_err(|_| anyhow::anyhow!("Embeat connection unavailable"))?;
        search(&conn, &track)
    })
    .await?
}

fn search(db: &Connection, track: &TrackQuery) -> Result<Option<Value>> {
    let (digest, predicate, args, seconds) = match track {
        TrackQuery::Spotify { track_id } => (
            "hash(?::VARCHAR)",
            "track_id = ?",
            vec![track_id.as_str()],
            None,
        ),
        TrackQuery::Isrc { isrc } => (
            "hash(?::VARCHAR)",
            "upper(replace(isrc,'-','')) = ?",
            vec![isrc.as_str()],
            None,
        ),
        TrackQuery::Text {
            artist,
            title,
            seconds,
        } => (
            "hash(lower(?),lower(?))",
            "lower(trim(artist_name))=lower(?) AND lower(trim(track_name))=lower(?)",
            vec![artist.trim(), title.trim()],
            *seconds,
        ),
    };
    let duration = seconds
        .map(|s| format!(" AND abs(duration::BIGINT - {s}) <= 3"))
        .unwrap_or_default();
    let mut parts = Vec::new();
    for i in 0..3 {
        let mut stmt = db.prepare_cached(&format!(
            "SELECT pos FROM index{i} WHERE h={digest}{duration}
            ORDER BY popularity DESC NULLS LAST, pos LIMIT 21"
        ))?;
        let ids = stmt
            .query_map(params_from_iter(args.iter().copied()), |r| {
                r.get::<_, u32>(0).map(|p| p.to_string())
            })?
            .collect::<duckdb::Result<Vec<_>>>()?;
        if !ids.is_empty() {
            parts.push(format!(
                "SELECT * FROM tracks{i} WHERE pos IN ({})",
                ids.join(",")
            ));
        }
    }
    if parts.is_empty() {
        return Ok(None);
    }
    // Recheck the actual strings after the hash lookup. Preserve FLOAT values as f64 in JSON.
    let mut stmt=db.prepare(&format!(r#"SELECT to_json(t)::VARCHAR FROM (
        SELECT track_id,track_name,isrc,artist_id,artist_name,artist_genres,
        artist_popularity::DOUBLE AS artist_popularity,album_id,album_name,nullif(release_year,0) AS release_year,
        duration,popularity::DOUBLE AS popularity,explicit,tempo,time_signature,nullif("key",-1) AS "key",mode,
        danceability::DOUBLE AS danceability,energy::DOUBLE AS energy,loudness::DOUBLE AS loudness,
        speechiness::DOUBLE AS speechiness,acousticness::DOUBLE AS acousticness,
        instrumentalness::DOUBLE AS instrumentalness,liveness::DOUBLE AS liveness,valence::DOUBLE AS valence
        FROM ({}) WHERE {predicate}{duration}
        ORDER BY popularity DESC NULLS LAST,track_id LIMIT 21) t"#,parts.join(" UNION ALL ")))?;
    let mut rows = stmt.query(params_from_iter(args))?;
    let mut candidates = Vec::<Value>::new();
    while let Some(row) = rows.next()? {
        candidates.push(serde_json::from_str(&row.get::<_, String>(0)?)?);
    }
    if candidates.is_empty() {
        return Ok(None);
    }
    let truncated = candidates.len() > 20;
    candidates.truncate(20);
    Ok(Some(
        json!({"source":"GD-Studio/embeat_45m_spotify_tracks","creator":"GD Studio",
        "url":"https://huggingface.co/datasets/GD-Studio/embeat_45m_spotify_tracks",
        "license":"CC BY-NC 4.0","license_url":"https://creativecommons.org/licenses/by-nc/4.0/",
        "notice":"For study purposes only. Non-commercial use. No warranties.",
        "credits":["Anna's Archive","Every Noise at Once"],
        "changes":"Selected tracks and fields. Unknown year and key converted to null.",
        "truncated":truncated,"candidates":candidates}),
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    #[ignore = "requires the packed Embeat snapshot"]
    fn snapshot() -> Result<()> {
        let db = open(Path::new(&std::env::var("EMBEAT_INDEX")?))?;
        let conn = db.lock().unwrap();
        for (q, n) in [
            (
                TrackQuery::Spotify {
                    track_id: "2plbrEY59IikOBgBGLjaoe".into(),
                },
                1,
            ),
            (
                TrackQuery::Isrc {
                    isrc: "USUM72409273".into(),
                },
                4,
            ),
            (
                TrackQuery::Text {
                    artist: "bruno mars".into(),
                    title: "Die With A Smile".into(),
                    seconds: Some(251),
                },
                5,
            ),
        ] {
            let r = search(&conn, &q)?.unwrap();
            assert_eq!(r["candidates"].as_array().unwrap().len(), n);
            assert_eq!(r["candidates"][0]["track_id"], "2plbrEY59IikOBgBGLjaoe");
        }
        assert!(
            search(
                &conn,
                &TrackQuery::Text {
                    artist: "Bruno Mars".into(),
                    title: "Die With A Smile".into(),
                    seconds: Some(1)
                }
            )?
            .is_none()
        );
        Ok(())
    }
}
