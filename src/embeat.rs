use super::*;
use sqlx::{Connection, SqliteConnection, sqlite::SqliteConnectOptions};
use std::collections::BTreeMap;

async fn open() -> anyhow::Result<SqliteConnection> {
    let path = env::var("SIDEB_EMBEAT_DB")?;
    Ok(SqliteConnection::connect_with(
        &SqliteConnectOptions::new()
            .filename(path)
            .read_only(true)
            .immutable(true),
    )
    .await?)
}

async fn tracks(db: &mut SqliteConnection, name: &str) -> anyhow::Result<Vec<Value>> {
    let rows=sqlx::query_scalar::<_,String>("SELECT json_object('artist',artist,'artistId',artist_id,'album',coalesce(album,''),'albumId',album_id,'year',year,'title',title,'id',track_id,'isrc',isrc,'duration',seconds,'genre',genres,'tempo',tempo,'energy',energy) FROM tracks WHERE name=? AND title<>''")
        .bind(name).fetch_all(db).await?;
    Ok(rows
        .iter()
        .map(|r| serde_json::from_str(r))
        .collect::<serde_json::Result<_>>()?)
}

pub async fn artist(Json(q): Json<Value>) -> Result<Response> {
    let name = text(&q, "artist");
    if name.is_empty() || name.len() > 512 || name.chars().any(char::is_control) {
        return Ok(StatusCode::BAD_REQUEST.into_response());
    }
    if env::var_os("SIDEB_EMBEAT_DB").is_none() {
        return Ok(Json(json!({"configured":false,"tracks":[]})).into_response());
    }
    let rows = tracks(&mut open().await?, &name.to_lowercase()).await?;
    Ok(Json(json!({"configured":true,"tracks":rows})).into_response())
}

fn text<'a>(v: &'a Value, k: &str) -> &'a str {
    v[k].as_str().unwrap_or_default().trim()
}

fn match_track(f: &Value, pins: &Value, rows: &[Value]) -> Value {
    let title = text(f, "title").to_lowercase();
    let album = text(f, "album").to_lowercase();
    let date = text(f, "date");
    let seconds = f["duration"].as_f64().unwrap_or_default();
    if title.is_empty()
        || seconds <= 0.
        || ["artist", "title"]
            .iter()
            .any(|k| !f["pathSources"][*k].is_null())
    {
        return json!({});
    }
    // Artist already matched by the index. Never guess between editions.
    let mut exact = rows.iter().filter(|r| {
        text(r, "title").to_lowercase() == title
            && r["duration"]
                .as_f64()
                .is_some_and(|d| (d - seconds).abs() <= 3.)
            && (album.is_empty() || text(r, "album").to_lowercase() == album)
            && (date.is_empty() || r["year"].is_null() || date.starts_with(&r["year"].to_string()))
    });
    let Some(r) = exact.next() else {
        return json!({});
    };
    if exact.next().is_some() {
        return json!({});
    }
    let mut patch = json!({"embeat":{"id":r["id"],"artistId":r["artistId"],"albumId":r["albumId"],"isrc":r["isrc"],"tempo":r["tempo"],"energy":r["energy"]}});
    let year = r["year"]
        .as_u64()
        .filter(|y| (1000..=9999).contains(y))
        .map(|y| y.to_string())
        .unwrap_or_default();
    for (k, v) in [
        ("genre", text(r, "genre")),
        ("album", text(r, "album")),
        ("date", year.as_str()),
    ] {
        if text(f, k).is_empty() && pins[k].is_null() && !v.is_empty() {
            patch[k] = json!(v);
        }
    }
    patch
}

async fn enrich(db: &SqlitePool) -> anyhow::Result<()> {
    let pending=sqlx::query_as::<_,(String,String,String,String)>("SELECT f.id,f.stamp,f.metadata,coalesce(l.pins,CASE WHEN f.metadata->>'source' IN ('manual','siftmesh') THEN f.metadata ELSE '{}' END)
        FROM catalog_files f LEFT JOIN revision_layers l ON l.seq=(f.metadata->>'revision')
        LEFT JOIN embeat_matches e ON e.file_id=f.id AND e.stamp=f.stamp AND e.revision=(f.metadata->>'revision')
        WHERE e.file_id IS NULL").fetch_all(db).await?;
    if pending.is_empty() {
        return Ok(());
    }
    let mut groups = BTreeMap::new();
    for (id, stamp, raw, pins) in pending {
        let f: Value = serde_json::from_str(&raw)?;
        groups
            .entry(text(&f, "artist").to_lowercase())
            .or_insert_with(Vec::new)
            .push((id, stamp, f, serde_json::from_str::<Value>(&pins)?));
    }
    let mut catalog = open().await?;
    let mut updates = vec![];
    for (name, files) in groups {
        let rows = if name.is_empty() {
            vec![]
        } else {
            tracks(&mut catalog, &name).await?
        };
        for (id, stamp, f, pins) in files {
            updates.push((
                id,
                stamp,
                f["revision"].as_i64().unwrap_or_default(),
                match_track(&f, &pins, &rows).to_string(),
            ));
        }
    }
    for batch in updates.chunks(500) {
        let mut tx = db.begin_with("BEGIN IMMEDIATE").await?;
        if !sqlx::query_scalar::<_, bool>("SELECT enabled FROM enrichment")
            .fetch_one(&mut *tx)
            .await?
        {
            break;
        }
        for (id, stamp, rev, patch) in batch {
            sqlx::query("INSERT OR REPLACE INTO embeat_matches SELECT id,stamp,?,? FROM files WHERE id=? AND stamp=? AND available=1 AND coalesce((SELECT max(seq) FROM revisions WHERE file_id=?),0)=?")
                .bind(rev).bind(patch).bind(id).bind(stamp).bind(id).bind(rev).execute(&mut *tx).await?;
        }
        sqlx::query("UPDATE catalog_state SET version=version+1")
            .execute(&mut *tx)
            .await?;
        tx.commit().await?;
    }
    Ok(())
}

pub async fn worker(s: App) {
    if env::var_os("SIDEB_EMBEAT_DB").is_none() {
        return;
    }
    let mut processed = None;
    loop {
        let version = sqlx::query_scalar::<_, i64>(
            "SELECT version FROM catalog_state WHERE (SELECT enabled FROM enrichment)=1",
        )
        .fetch_optional(&s.db)
        .await;
        match version {
            Ok(Some(v)) if Some(v) != processed && *s.scan.lock().await != "running" => {
                match enrich(&s.db).await {
                    Ok(()) => processed = Some(v),
                    Err(e) => eprintln!("Embeat: {e:#}"),
                }
            }
            Err(e) => eprintln!("Embeat: {e}"),
            _ => {}
        }
        tokio::time::sleep(std::time::Duration::from_secs(8)).await;
    }
}

#[test]
fn unique_only_and_preserve_pins() {
    let local = json!({"title":"Song","duration":180.5,"genre":"Rock"});
    let row = json!({"title":"song","duration":181,"year":2000,"genre":"Pop","album":"A","id":"x"});
    let patch = match_track(
        &local,
        &json!({"album":{"value":""}}),
        std::slice::from_ref(&row),
    );
    assert_eq!(patch["date"], "2000");
    assert_eq!(patch["embeat"]["id"], "x");
    assert!(patch.get("album").is_none() && patch.get("genre").is_none());
    assert_eq!(
        match_track(&local, &Value::Null, &[row.clone(), row.clone()]),
        json!({})
    );
    for (k, v) in [
        ("duration", json!(185)),
        ("album", json!("B")),
        ("date", json!("1999")),
        ("pathSources", json!({"title":"filename"})),
    ] {
        let mut wrong = local.clone();
        wrong[k] = v;
        assert_eq!(
            match_track(&wrong, &Value::Null, std::slice::from_ref(&row)),
            json!({})
        );
    }
}
