use super::*;
use rusqlite::{Connection, params};
use std::io::BufRead;

pub fn open(path: &Path) -> Result<Connection> {
    let db = Connection::open(path)?;
    db.execute_batch("PRAGMA journal_mode=WAL;
    CREATE TEMP TABLE misses(provider TEXT,query TEXT,expires INTEGER,PRIMARY KEY(provider,query)) WITHOUT ROWID;
    CREATE TABLE IF NOT EXISTS releases(id TEXT PRIMARY KEY,provider TEXT,artist TEXT,album TEXT,n INTEGER,data TEXT);
    CREATE INDEX IF NOT EXISTS by_name ON releases(artist,album,n);
    CREATE INDEX IF NOT EXISTS by_provider ON releases(provider);")?;
    Ok(db)
}

pub fn validate(e: &Edition) -> Result<()> {
    let name = source(&e.release).context("invalid release ID")?;
    ensure!(
        !e.album.trim().is_empty()
            && !e.album_artist.trim().is_empty()
            && !e.tracks.is_empty()
            && e.count == e.tracks.len() as u64,
        "incomplete edition"
    );
    for t in &e.tracks {
        let valid = if name == "lastfm" {
            t.recording == format!("{}:{}", e.release, t.track)
        } else {
            source(&t.recording) == Some(name)
        };
        ensure!(valid && !t.title.trim().is_empty(), "invalid track");
    }
    Ok(())
}

pub fn put(db: &Connection, e: &Edition) -> Result<()> {
    validate(e)?;
    db.execute(
        "INSERT OR REPLACE INTO releases VALUES(?,?,?,?,?,?)",
        params![
            e.release,
            source(&e.release),
            clean(&e.album_artist),
            clean(&e.album),
            e.count,
            serde_json::to_string(e)?
        ],
    )?;
    Ok(())
}

pub fn import(db: &mut Connection, reader: impl BufRead) -> Result<usize> {
    let tx = db.transaction()?;
    let mut count = 0;
    for line in reader.lines() {
        let value: Value =
            serde_json::from_str(&line?).with_context(|| format!("line {}", count + 1))?;
        if let Some(id) = value["delete"].as_str() {
            ensure!(
                value.as_object().is_some_and(|o| o.len() == 1) && source(id).is_some(),
                "invalid deletion"
            );
            tx.execute("DELETE FROM releases WHERE id=?", [id])?;
        } else if value["media"].is_array() && value["id"].is_string() {
            put(&tx, &sideb_musicbrainz::edition(&value))?;
        } else {
            put(&tx, &serde_json::from_value(value)?)?;
        }
        count += 1;
    }
    tx.commit()?;
    Ok(count)
}

pub fn lookup(db: &Connection, q: &Lookup) -> Result<Option<Value>> {
    let (sql, args) = match q {
        Lookup::Track { .. } => return Ok(None),
        Lookup::Id { release } => (
            "SELECT data FROM releases WHERE id=?",
            vec![release.clone()],
        ),
        Lookup::Album {
            artist,
            album,
            count,
        } => (
            "SELECT data FROM releases WHERE artist=? AND album=? AND n=? LIMIT 2",
            vec![clean(artist), clean(album), count.to_string()],
        ),
    };
    let mut stmt = db.prepare_cached(sql)?;
    let mut rows = stmt.query(rusqlite::params_from_iter(args))?;
    let Some(row) = rows.next()? else {
        return Ok(None);
    };
    let data: Edition = serde_json::from_slice(row.get_ref(0)?.as_bytes()?)?;
    ensure!(rows.next()?.is_none(), "ambiguous edition");
    Ok(Some(json!(data)))
}
