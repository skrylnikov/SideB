use super::*;
use serde::{Deserialize, Serialize};

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Entry {
    id: String,
    title: String,
    artist: String,
    album: String,
    #[serde(default)]
    recording: String,
    origin: Option<String>,
}
#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Rules {
    genre: String,
    from: Option<u16>,
    to: Option<u16>,
    low: Option<u8>,
    high: Option<u8>,
    plays: Option<u32>,
    days: Option<u32>,
    liked: bool,
}
#[derive(Serialize, Deserialize)]
struct Content {
    items: Vec<Entry>,
    rules: Option<Rules>,
}
#[derive(Deserialize)]
pub struct Change {
    request: Option<String>,
    id: Option<i64>,
    version: Option<i64>,
    name: String,
    content: Content,
    #[serde(default)]
    delete: bool,
}

pub async fn lists(State(s): State<App>) -> Result<Json<Value>> {
    let rows = sqlx::query_as::<_, (i64, i64, String, String)>(
        "SELECT id,version,name,content FROM playlists ORDER BY id DESC",
    )
    .fetch_all(&s.db)
    .await?;
    let mut lists = vec![];
    for (id, version, name, raw) in rows {
        let content: Content = serde_json::from_str(&raw)?;
        lists.push(json!({"id":id,"version":version,"name":name,"content":content}));
    }
    Ok(Json(json!(lists)))
}

pub async fn save(State(s): State<App>, Json(data): Json<Change>) -> Result<Response> {
    let name = data.name.trim();
    let content = &data.content;
    if name.is_empty()
        || name.chars().count() > 100
        || content.items.iter().any(|e| e.id.is_empty())
        || content.rules.as_ref().is_some_and(|r| {
            !content.items.is_empty()
                || r.low.unwrap_or(0) > r.high.unwrap_or(100)
                || r.high.unwrap_or(100) > 100
                || r.from.unwrap_or(0) > r.to.unwrap_or(9999)
        })
    {
        return Ok((
            StatusCode::BAD_REQUEST,
            "Проверьте название и диапазоны фильтров",
        )
            .into_response());
    }
    let raw = serde_json::to_string(content)?;
    let mut tx = s.db.begin().await?;
    if let Some(request) = &data.request {
        if uuid::Uuid::parse_str(request).is_err() {
            return Ok(StatusCode::BAD_REQUEST.into_response());
        }
        let inserted = sqlx::query("INSERT OR IGNORE INTO playlist_changes VALUES(?,0)")
            .bind(request)
            .execute(&mut *tx)
            .await?;
        if inserted.rows_affected() == 0 {
            let id: i64 =
                sqlx::query_scalar("SELECT playlist FROM playlist_changes WHERE request=?")
                    .bind(request)
                    .fetch_one(&mut *tx)
                    .await?;
            return Ok(Json(json!({"id":id})).into_response());
        }
    }
    let id = if let Some(id) = data.id {
        let result = if data.delete {
            sqlx::query("DELETE FROM playlists WHERE id=? AND version=?")
                .bind(id)
                .bind(data.version)
                .execute(&mut *tx)
                .await?
        } else {
            sqlx::query(
                "UPDATE playlists SET name=?,content=?,version=version+1 WHERE id=? AND version=?",
            )
            .bind(name)
            .bind(raw)
            .bind(id)
            .bind(data.version)
            .execute(&mut *tx)
            .await?
        };
        if result.rows_affected() == 0 {
            return Ok(StatusCode::CONFLICT.into_response());
        }
        id
    } else if !data.delete {
        sqlx::query("INSERT INTO playlists(name,content) VALUES(?,?)")
            .bind(name)
            .bind(raw)
            .execute(&mut *tx)
            .await?
            .last_insert_rowid()
    } else {
        return Ok(StatusCode::BAD_REQUEST.into_response());
    };
    if let Some(request) = data.request {
        sqlx::query("UPDATE playlist_changes SET playlist=? WHERE request=?")
            .bind(id)
            .bind(request)
            .execute(&mut *tx)
            .await?;
    }
    tx.commit().await?;
    Ok(Json(json!({"id":id})).into_response())
}

#[derive(Deserialize)]
pub struct Range {
    since: i64,
    before: Option<i64>,
    seq: Option<i64>,
}
pub async fn history(State(s): State<App>, Query(q): Query<Range>) -> Result<Json<Value>> {
    let rows = sqlx::query_as::<
        _,
        (
            i64,
            i64,
            String,
            String,
            Option<f64>,
            Option<String>,
            Option<String>,
        ),
    >(
        "SELECT seq,at_ms,kind,track,seconds,mode,details FROM listening_events
         LEFT JOIN listening_details ON event=seq
         WHERE kind IN ('heard','finish') AND at_ms IS NOT NULL AND at_ms>=?
         AND (at_ms,seq)<(?,?) ORDER BY at_ms DESC,seq DESC LIMIT 1000",
    )
    .bind(q.since)
    .bind(q.before.unwrap_or(i64::MAX))
    .bind(q.seq.unwrap_or(i64::MAX))
    .fetch_all(&s.db)
    .await?;
    let mut events = vec![];
    for (seq, at, kind, track, seconds, mode, details) in rows {
        let item = details
            .map(|raw| serde_json::from_str::<Entry>(&raw))
            .transpose()?;
        events.push(json!({"seq":seq,"at":at,"kind":kind,"track":track,"seconds":seconds,"mode":mode,"item":item}));
    }
    Ok(Json(json!(events)))
}
