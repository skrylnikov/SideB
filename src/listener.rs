use super::*;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};

use sideb_recommendations::{Model, Taste, Vector, reward};
#[derive(Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
struct Listener {
    taste: BTreeMap<String, Taste>,
    albums: BTreeSet<String>,
    dates: bool,
    model: Model,
    contexts: BTreeMap<String, Model>,
    less_artists: BTreeMap<String, String>,
    imported: bool,
    dates_cleared: bool,
    dates_cleared_at: Option<u64>,
}
impl Default for Listener {
    fn default() -> Self {
        Self {
            taste: BTreeMap::new(),
            albums: BTreeSet::new(),
            dates: true,
            model: Model::default(),
            contexts: BTreeMap::new(),
            less_artists: BTreeMap::new(),
            imported: false,
            dates_cleared: false,
            dates_cleared_at: None,
        }
    }
}
#[derive(Deserialize)]
pub struct Since {
    version: Option<i64>,
}
// Keep the underlying history separate so splitting a group is reversible.
async fn aliases(db: &mut sqlx::SqliteConnection) -> anyhow::Result<Vec<(String, String, bool)>> {
    Ok(sqlx::query_as(
        "WITH keys AS (
            SELECT c.file_id,c.leader,coalesce(nullif(f.metadata->>'recording',''),c.file_id) AS k,
                CASE WHEN f.metadata->>'source'='auto' THEN json_array(f.album_key->>1,f.album_key->>0)
                ELSE coalesce(nullif(f.metadata->>'release',''),json_array(f.album_credit,f.metadata->>'album')) END AS album
            FROM copy_links c LEFT JOIN album_editions f ON c.file_id=f.id WHERE merged
         ) SELECT x.k,y.k,0 FROM keys x JOIN keys y ON y.file_id=x.leader WHERE x.k<>y.k
           UNION SELECT x.album,y.album,1 FROM keys x JOIN keys y ON y.file_id=x.leader WHERE x.album<>y.album",
    )
    .fetch_all(db)
    .await?)
}

async fn profile(db: &SqlitePool, raw: &str) -> anyhow::Result<Listener> {
    let mut p: Listener = serde_json::from_str(raw)?;
    let mut conn = db.acquire().await?;
    for (from, to, album) in aliases(&mut conn).await? {
        if album {
            if p.albums.contains(&from) {
                p.albums.insert(to);
            }
            continue;
        }
        if let Some(old) = p.taste.get(&from).cloned() {
            let item = p.taste.entry(to).or_default();
            item.plays = item.plays.saturating_add(old.plays);
            item.heard |= old.heard;
            item.last_heard = item.last_heard.max(old.last_heard);
            item.snoozed_until = item.snoozed_until.max(old.snoozed_until);
            if old.year > item.year {
                item.year = old.year;
                item.yearly = 0;
            }
            if old.year == item.year {
                item.yearly = item.yearly.saturating_add(old.yearly);
            }
            if !item.liked && !item.hidden {
                item.liked = old.liked;
                item.hidden = old.hidden;
            }
        }
    }
    Ok(p)
}

pub async fn read(State(s): State<App>, Query(q): Query<Since>) -> Result<Json<Value>> {
    let (version, state) = sqlx::query_as::<_, (i64, Option<String>)>(
        "SELECT version,CASE WHEN version=? THEN NULL ELSE state END FROM listener WHERE id=1",
    )
    .bind(q.version)
    .fetch_one(&s.db)
    .await?;
    let Some(state) = state else {
        return Ok(Json(json!({"version":version})));
    };
    let profile = profile(&s.db, &state).await?;
    Ok(Json(json!({"version":version,"profile":profile})))
}

#[derive(Deserialize)]
pub struct Event {
    id: String,
    kind: String,
    track: Option<String>,
    mode: Option<String>,
    seconds: Option<f64>,
    at: Option<u64>,
    year: Option<u32>,
    value: Option<bool>,
    context: Option<Vector>,
    situation: Option<String>,
    until: Option<u64>,
    item: Option<collection::Entry>,
    legacy: Option<Listener>,
    from: Option<String>,
}
impl Event {
    fn valid(&self) -> bool {
        if self.id.is_empty()
            || self.id.len() > 128
            || self.seconds.is_some_and(|n| !(0.0..=1e8).contains(&n))
            || self.at.is_some_and(|t| t > 8_640_000_000_000_000)
            || self
                .context
                .is_some_and(|v| v[6] != 1. || v.iter().any(|a| !(0.0..=1.).contains(a)))
        {
            return false;
        }
        let track = self.track.as_ref().is_some_and(|s| !s.is_empty());
        match self.kind.as_str() {
            "snooze" => track && self.until.is_some_and(|t| t <= 8_640_000_000_000_000),
            "lessArtist" => track && self.value.is_some() && self.from.is_some(),
            "import" => self.legacy.is_some(),
            "dates" => self.value.is_some(),
            "clearDates" | "reset" => true,
            "like" | "hide" | "album" => track && self.value.is_some(),
            "start" | "heard" | "skip" | "next" => track,
            "finish" => track && self.year.is_some(),
            "identity" => track && self.from.is_some() && self.value.is_some(),
            _ => false,
        }
    }
}

pub async fn write(State(s): State<App>, Json(events): Json<Vec<Event>>) -> Result<Response> {
    if events.is_empty() || events.len() > 100 || !events.iter().all(Event::valid) {
        return Ok(StatusCode::BAD_REQUEST.into_response());
    }
    let mut tx = s.db.begin_with("BEGIN IMMEDIATE").await?;
    let raw: String = sqlx::query_scalar("SELECT state FROM listener WHERE id=1")
        .fetch_one(&mut *tx)
        .await?;
    let mut p: Listener = serde_json::from_str(&raw)?;
    let linked = if events
        .iter()
        .any(|e| matches!(e.kind.as_str(), "like" | "hide" | "snooze" | "album"))
    {
        aliases(&mut tx).await?
    } else {
        Vec::new()
    };
    let mut changed = false;
    for e in events {
        let reward = e.context.and_then(|_| reward(&e.kind, e.value));
        let at = e.at.filter(|at| {
            p.dates && e.kind != "dates" && p.dates_cleared_at.is_none_or(|cutoff| *at > cutoff)
        });
        let added = sqlx::query(
            "INSERT INTO listening_events(event_id,kind,track,mode,seconds,context,reward,at_ms,value)
             VALUES(?,?,?,?,?,?,?,?,?) ON CONFLICT(event_id) DO NOTHING",
        )
            .bind(e.id).bind(&e.kind).bind(&e.track).bind(e.mode).bind(e.seconds)
            .bind(e.context.map(|x|json!(x).to_string())).bind(reward).bind(at.map(|n|n as i64)).bind(e.value)
            .execute(&mut *tx).await?;
        if added.rows_affected() == 0 {
            continue;
        }
        if at.is_some()
            && matches!(e.kind.as_str(), "heard" | "finish")
            && let Some(item) = &e.item
        {
            sqlx::query("INSERT INTO listening_details(event,details) VALUES(?,?)")
                .bind(added.last_insert_rowid())
                .bind(serde_json::to_string(item)?)
                .execute(&mut *tx)
                .await?;
        }
        changed = true;
        let key = e.track.unwrap_or_default();
        let value = e.value.unwrap_or(false);
        for (alias, leader, album) in &linked {
            if *album {
                if e.kind == "album" && leader == &key && !value {
                    p.albums.remove(alias);
                }
                continue;
            }
            if leader == &key
                && let Some(t) = p.taste.get_mut(alias)
            {
                match e.kind.as_str() {
                    "like" | "hide" => {
                        t.liked = false;
                        t.hidden = false;
                    }
                    "snooze" => t.snoozed_until = None,
                    _ => {}
                }
            }
        }
        match e.kind.as_str() {
            "import" => {
                let old = e.legacy.unwrap();
                if !p.imported {
                    p.dates &= old.dates;
                    if p.model.count == 0
                        && old.model.count < 1_000_000_000
                        && old
                            .model
                            .weights
                            .iter()
                            .chain(old.model.inverse.iter().flatten())
                            .all(|n| n.abs() < 100.)
                    {
                        p.model = old.model;
                    }
                    p.albums.extend(old.albums);
                    p.imported = true;
                }
                for (id, mut item) in old.taste {
                    if p.dates_cleared {
                        item.last_heard = None;
                    }
                    p.taste.entry(id).or_insert(item);
                }
            }
            "dates" => p.dates = value,
            "clearDates" => {
                for t in p.taste.values_mut() {
                    t.last_heard = None;
                }
                p.dates_cleared = true;
                // Offline clients may deliver previously unseen events after the purge.
                let now = std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)?
                    .as_millis() as u64;
                p.dates_cleared_at = Some(now.max(p.dates_cleared_at.unwrap_or_default()));
                sqlx::query("DELETE FROM listening_details")
                    .execute(&mut *tx)
                    .await?;
                sqlx::query("UPDATE listening_events SET at_ms=NULL WHERE at_ms IS NOT NULL")
                    .execute(&mut *tx)
                    .await?;
            }
            "reset" => {
                p.model = Model::default();
                p.contexts.clear();
                p.imported = true;
            }
            "snooze" => {
                p.taste.entry(key).or_default().snoozed_until = e.until.filter(|t| *t > 0);
            }
            "lessArtist" => {
                if value {
                    p.less_artists.insert(key, e.from.unwrap());
                } else {
                    p.less_artists.remove(&key);
                }
            }
            "album" => {
                if value {
                    p.albums.insert(key);
                } else {
                    p.albums.remove(&key);
                }
            }
            "identity" => {
                let from = e.from.unwrap();
                if !p.taste.contains_key(&key)
                    && let Some(t) = p.taste.get(&from).cloned()
                {
                    p.taste.insert(key, t);
                    if value {
                        p.taste.remove(&from);
                    }
                }
            }
            "like" | "hide" => {
                let t = p.taste.entry(key).or_default();
                t.liked = e.kind == "like" && value;
                t.hidden = e.kind == "hide" && value;
            }
            "heard" | "finish" => {
                let t = p.taste.entry(key).or_default();
                t.heard = true;
                t.last_heard = t.last_heard.max(at);
                if let Some(year) = e.year.filter(|_| e.kind == "finish") {
                    t.plays = t.plays.saturating_add(1);
                    if year > t.year {
                        t.year = year;
                        t.yearly = 0;
                    }
                    if year == t.year {
                        t.yearly = t.yearly.saturating_add(1);
                    }
                }
            }
            _ => {}
        }
        if let (Some(x), Some(r)) = (e.context, reward) {
            p.model.observe(x, r);
            if let Some(key) = e.situation
                && (matches!(key.as_str(), "work" | "sport" | "rest")
                    || (p.dates && matches!(key.as_str(), "morning" | "day" | "evening" | "night")))
            {
                p.contexts.entry(key).or_default().observe(x, r);
            }
        }
    }
    if changed {
        sqlx::query("UPDATE listener SET version=version+1,state=? WHERE id=1")
            .bind(serde_json::to_string(&p)?)
            .execute(&mut *tx)
            .await?;
    }
    tx.commit().await?;
    Ok(StatusCode::NO_CONTENT.into_response())
}

mod recommendations;
pub use recommendations::{Catalog, recommend};

#[tokio::test]
async fn late_delivery_after_clear_keeps_counts_only() -> anyhow::Result<()> {
    let dir = tempfile::tempdir()?;
    let s = jobs::test_app(dir.path(), vec![]).await?;
    let send = |events| {
        write(
            State(s.clone()),
            Json(serde_json::from_value(events).unwrap()),
        )
    };
    let mut event = json!({"id":"first","kind":"finish","year":2026,"track":"a","at":1,
        "item":{"id":"a","title":"Track","artist":"Artist","album":"Album"}});
    send(json!([event, {"id":"clear","kind":"clearDates"}]))
        .await
        .unwrap();
    event["id"] = json!("late");
    send(json!([event, event])).await.unwrap();
    let load = || sqlx::query_scalar::<_, String>("SELECT state FROM listener").fetch_one(&s.db);
    let p: Listener = serde_json::from_str(&load().await?)?;
    assert_eq!(p.taste["a"].plays, 2);
    assert_eq!(p.taste["a"].last_heard, None);
    assert_eq!(
        sqlx::query_scalar::<_, i64>("SELECT count(*) FROM listening_details")
            .fetch_one(&s.db)
            .await?,
        0
    );
    event["id"] = json!("new");
    event["at"] = json!(p.dates_cleared_at.unwrap() + 1);
    send(json!([event])).await.unwrap();
    let p: Listener = serde_json::from_str(&load().await?)?;
    assert_eq!(p.taste["a"].last_heard, event["at"].as_u64());
    Ok(())
}
