use super::*;
use sideb_sdk::Edition;
use std::collections::HashSet;
use tokio::time::{Duration, sleep};

fn text<'a>(v: &'a Value, k: &str) -> &'a str {
    v[k].as_str().unwrap_or_default()
}
fn clean(s: &str) -> String {
    s.split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .to_lowercase()
}
fn num(s: &str) -> Option<u32> {
    s.split('/').next()?.trim().parse().ok().filter(|n| *n > 0)
}
fn same(a: &str, b: &str) -> bool {
    !a.trim().is_empty() && clean(a) == clean(b)
}
fn same_title(local: &str, remote: &str) -> bool {
    let key = |s: &str| {
        clean(
            &s.to_lowercase()
                .replace("и\u{306}", "й")
                .replace("е\u{308}", "е")
                .replace('ё', "е")
                .replace(['-', '‑', '–', '—'], " "),
        )
    };
    let title = key(local);
    !title.is_empty() && title == key(remote)
}
fn compatible(old: &str, new: &str) -> bool {
    old.is_empty() || old == new
}

fn valid_id(id: &str) -> bool {
    if let Some((source, key)) = id.split_once(':') {
        return match source {
            "itunes" | "deezer" => key.parse::<u64>().is_ok_and(|n| n > 0),
            "lastfm" => key.starts_with('[') && key.len() < 400,
            _ => false,
        };
    }
    uuid::Uuid::try_parse(id).is_ok()
}
struct Album {
    key: String,
    signature: String,
    artist: String,
    name: String,
    files: Vec<(String, Value)>,
    details: Vec<Value>,
}
impl Album {
    fn query(&self) -> String {
        format!(
            "artist:{} AND release:{}",
            json!(self.artist),
            json!(self.name)
        )
    }
    fn matches_edition(&self, e: &Edition) -> bool {
        same(&self.artist, &e.album_artist)
            && same(&self.name, &e.album)
            && (e.count == 0 || e.count == self.files.len() as u64)
    }
    fn candidate<'a>(&self, results: &'a [Edition]) -> Option<&'a Edition> {
        // A full result page could hide more editions.
        if results.len() >= 20 {
            return None;
        }
        let mut exact = results.iter().filter(|e| self.matches_edition(e));
        let e = exact.next()?;
        (exact.next().is_none() && valid_id(&e.release)).then_some(e)
    }

    fn patches(&self, e: &Edition) -> Option<Vec<Value>> {
        if self.files.len() < 2
            || self.files.len() != e.tracks.len()
            || self.candidate(std::slice::from_ref(e)).is_none()
        {
            return None;
        }
        let mut used = HashSet::new();
        let mut patches = vec![];
        for (_, f) in &self.files {
            let disc = if text(f, "disc").is_empty() {
                1
            } else {
                num(text(f, "disc"))?
            };
            let track = num(text(f, "track"))?;
            if !used.insert((disc, track)) {
                return None;
            }
            let t = e
                .tracks
                .iter()
                .find(|t| num(&t.disc) == Some(disc) && num(&t.track) == Some(track))?;
            let duration = f["duration"].as_f64()?;
            if duration <= 0.
                || t.seconds <= 0.
                || (duration - t.seconds).abs() > 3.
                || !(same(text(f, "artist"), &t.artist)
                    || (artists::lead_only(f, &t.artist, &e.album_artist)
                        && t.credits.iter().all(|c| same(&c.name, &t.artist))))
                || !same_title(text(f, "title"), &t.title)
                || !valid_id(&t.recording)
                || !compatible(text(f, "recording"), &t.recording)
                || !compatible(text(f, "releaseGroup"), &e.release_group)
                || !compatible(text(f, "artistIds"), &t.artist_ids)
                || !compatible(text(f, "albumArtistIds"), &e.album_artist_ids)
                || !e.date.is_empty()
                    && !compatible(
                        text(f, "date").get(..4).unwrap_or_default(),
                        e.date.get(..4).unwrap_or_default(),
                    )
            {
                return None;
            }
            let mut patch = json!({"album":e.album,"albumArtist":e.album_artist,"release":e.release,
                "albumArtistIds":e.album_artist_ids,"releaseGroup":e.release_group,"title":t.title,
                "credits":t.credits,"artist":t.artist,"artistIds":t.artist_ids,"disc":t.disc,"track":t.track,"recording":t.recording});
            if text(f, "genre").is_empty() && !e.genre.is_empty() {
                patch["genre"] = json!(e.genre)
            }
            if !e.date.is_empty() && e.date.len() >= text(f, "date").len() {
                patch["date"] = json!(e.date)
            }
            patches.push(patch)
        }
        Some(patches)
    }
}

async fn inspect_source(
    s: &App,
    a: &mut Album,
    source: &str,
) -> anyhow::Result<(&'static str, Vec<Value>)> {
    let query = if source == "musicbrainz" {
        a.query()
    } else {
        json!([a.artist, a.name]).to_string()
    };
    let results: Vec<Edition> =
        serde_json::from_value(providers::metadata(s, source, "releases", &query).await?)?;
    let candidate = a.candidate(&results);
    if results.is_empty() {
        a.details.push(json!({"source":source,"reason":"missing"}));
        return Ok(("missing", vec![]));
    }
    let reason = if candidate.is_some() {
        "tracks"
    } else if results.iter().any(|e| a.matches_edition(e)) {
        "ambiguous"
    } else {
        "mismatch"
    };
    let mut choices: Vec<_> = results.iter().filter(|e| valid_id(&e.release)).collect();
    choices.sort_by_key(|e| !a.matches_edition(e));
    let choices: Vec<_> = choices.into_iter().take(3).map(|e| {
        json!({"release":e.release,"album":e.album,"albumArtist":e.album_artist,"date":e.date,"count":e.count,"country":e.country,"label":e.label})
    }).collect();
    a.details
        .push(json!({"source":source,"reason":reason,"choices":choices}));
    if let Some(candidate) = candidate {
        if !candidate.tracks.is_empty()
            && let Some(patches) = a.patches(candidate)
        {
            return Ok(("matched", patches));
        }
        if candidate.tracks.is_empty() {
            let detail: Vec<Edition> = serde_json::from_value(
                providers::metadata(s, source, "release", &candidate.release).await?,
            )?;
            if let Some(e) = detail.first()
                && e.release == candidate.release
                && let Some(patches) = a.patches(e)
            {
                return Ok(("matched", patches));
            }
        }
    }
    Ok(("review", vec![]))
}

async fn paused(db: &SqlitePool) -> anyhow::Result<Vec<String>> {
    Ok(sqlx::query_scalar(
        "SELECT provider FROM metadata_backoff WHERE retry_after>unixepoch() ORDER BY provider",
    )
    .fetch_all(db)
    .await?)
}

async fn inspect(
    s: &App,
    a: &mut Album,
    paused: &[String],
) -> anyhow::Result<(&'static str, Vec<Value>)> {
    if a.files.len() < 2 || a.query().len() > 400 {
        a.details
            .push(json!({"reason":if a.files.len()<2 {"single"} else {"long"}}));
        return Ok(("review", vec![]));
    }
    let query = json!({"artist":a.artist,"album":a.name,"count":a.files.len()});
    if let Some(edition) = mesh::community::edition(s, query).await
        && let Some(patches) = a.patches(&edition)
    {
        return Ok(("matched", patches));
    }
    let mut review = false;
    let mut retry = false;
    for source in s.providers.sources() {
        if paused.iter().any(|name| name == source) {
            a.details.push(json!({"source":source,"reason":"paused"}));
            retry = true;
            continue;
        }
        if !sqlx::query_scalar::<_, bool>("SELECT enabled FROM enrichment")
            .fetch_one(&s.db)
            .await?
        {
            break;
        }
        match inspect_source(s, a, source).await {
            Ok(result @ ("matched", _)) => return Ok(result),
            Ok(("review", _)) => review = true,
            Ok(_) => {}
            Err(error) => {
                // Request URLs may include API keys and private library queries.
                let reason = match error.downcast_ref::<reqwest::Error>() {
                    Some(e) if e.is_timeout() => "HTTP timeout".to_owned(),
                    Some(e) if e.is_connect() => "connection failed".to_owned(),
                    Some(e) if e.is_decode() => "invalid response".to_owned(),
                    Some(e) => e.status().map_or_else(
                        || "HTTP request failed".to_owned(),
                        |status| status.to_string(),
                    ),
                    None if error.is::<tokio::time::error::Elapsed>() => "timeout".to_owned(),
                    None => "metadata lookup failed".to_owned(),
                };
                if let Some(detail) = a.details.last_mut().filter(|d| d["source"] == source) {
                    detail["reason"] = json!("error");
                    detail["error"] = json!(reason);
                } else {
                    a.details
                        .push(json!({"source":source,"reason":"error","error":reason}));
                }
                let delay = if source == "musicbrainz" { 30 } else { 300 };
                eprintln!("Metadata provider {source}: {reason}, retry in {delay}s");
                sqlx::query("INSERT OR REPLACE INTO metadata_backoff VALUES(?,unixepoch()+?)")
                    .bind(source)
                    .bind(delay)
                    .execute(&s.db)
                    .await?;
                retry = true;
            }
        }
    }
    let status = match (review, retry) {
        (true, true) => "review_retry",
        (true, false) => "review",
        (false, true) => "retry",
        (false, false) => "missing",
    };
    Ok((status, vec![]))
}

// Include file stamps and membership so a partial scan or replaced file
// cannot reuse a previous result. Owner overrides are reapplied when saving a match.
const GROUPS:&str="WITH grouped AS (
 SELECT album_key,'v4:'||group_concat(id||':'||stamp||iif(instr(tags->>'artist',';')>0,':credits1',''),'|' ORDER BY id) AS signature,count(*) AS n
 FROM album_files WHERE json_extract(album_key,'$[0]')<>'' AND json_extract(album_key,'$[1]')<>''
 GROUP BY album_key HAVING max(CASE WHEN json_extract(metadata,'$.revision')=0 OR EXISTS(
 SELECT 1 FROM revision_layers l WHERE l.seq=json_extract(metadata,'$.revision') AND l.provider='file'
 ) THEN 0 ELSE 1 END)=0
 AND max(length(coalesce(json_extract(metadata,'$.release'),'')))=0)
 SELECT g.album_key,g.signature,json_extract(g.album_key,'$[0]'),json_extract(g.album_key,'$[1]') FROM grouped g LEFT JOIN album_checks a ON a.album_key=g.album_key
 WHERE a.signature IS NULL OR a.signature<>g.signature OR (a.status='missing' AND a.checked<unixepoch()-604800)
 OR (a.status IN ('retry','review_retry') AND a.checked<unixepoch()-300)
 ORDER BY CASE WHEN a.signature=g.signature THEN a.checked ELSE 0 END,n DESC,g.album_key LIMIT 1";

async fn next(db: &SqlitePool) -> anyhow::Result<Option<Album>> {
    let Some((key, signature, name, artist)) =
        sqlx::query_as::<_, (String, String, String, String)>(GROUPS)
            .fetch_optional(db)
            .await?
    else {
        return Ok(None);
    };
    let rows = sqlx::query_as::<_, (String, String)>(
        "SELECT id,tags FROM album_files WHERE album_key=? ORDER BY id",
    )
    .bind(&key)
    .fetch_all(db)
    .await?;
    let mut files = vec![];
    for (id, tags) in rows {
        files.push((id, serde_json::from_str(&tags)?))
    }
    Ok(Some(Album {
        key,
        signature,
        name,
        artist,
        files,
        details: vec![],
    }))
}

async fn save(db: &SqlitePool, a: &Album, status: &str, patches: Vec<Value>) -> anyhow::Result<()> {
    let mut tx = db.begin_with("BEGIN IMMEDIATE").await?;
    let current=sqlx::query_scalar::<_,String>("SELECT 'v4:'||group_concat(id||':'||stamp||iif(instr(tags->>'artist',';')>0,':credits1',''),'|' ORDER BY id) FROM album_files
     WHERE album_key=? AND (SELECT enabled FROM enrichment)=1 GROUP BY album_key HAVING max(CASE WHEN json_extract(metadata,'$.revision')=0 OR EXISTS(
 SELECT 1 FROM revision_layers l WHERE l.seq=json_extract(metadata,'$.revision') AND l.provider='file'
 ) THEN 0 ELSE 1 END)=0")
        .bind(&a.key).fetch_optional(&mut *tx).await?;
    if current.as_ref() != Some(&a.signature) {
        return Ok(());
    }
    if status == "matched" {
        anyhow::ensure!(a.files.len() == patches.len(), "Incomplete match");
        for ((id, _), fields) in a.files.iter().zip(patches) {
            anyhow::ensure!(
                metadata::write(&mut tx, id, None, "auto", &fields).await?
                    == StatusCode::NO_CONTENT,
                "Album changed"
            );
        }
    }
    sqlx::query(
        "INSERT OR REPLACE INTO album_checks(album_key,signature,status,details) VALUES(?,?,?,?)",
    )
    .bind(&a.key)
    .bind(&a.signature)
    .bind(status)
    .bind((status != "matched").then(|| json!(a.details).to_string()))
    .execute(&mut *tx)
    .await?;
    sqlx::query("UPDATE catalog_state SET version=version+1")
        .execute(&mut *tx)
        .await?;
    tx.commit().await?;
    Ok(())
}

async fn artwork(s: &App) -> anyhow::Result<()> {
    let Some(plugin) = &s.providers.artwork else {
        return Ok(());
    };
    let rows = sqlx::query_as::<_, (String, String)>(
        "SELECT path,json_extract(metadata,'$.release') AS mbid FROM catalog_files
        WHERE json_extract(tags,'$.cover')=0 AND length(json_extract(metadata,'$.release'))=36
        AND NOT EXISTS(SELECT 1 FROM release_art WHERE release=json_extract(metadata,'$.release')
          AND (jpeg IS NOT NULL OR retry_after>unixepoch()))",
    )
    .fetch_all(&s.db)
    .await?;
    for (path, id) in rows {
        if uuid::Uuid::try_parse(&id).is_err()
            || catalog::folder_art(std::path::Path::new(&path)).is_some()
        {
            continue;
        }
        let (image, delay) =
            match tokio::time::timeout(Duration::from_secs(30), plugin.front(&id)).await {
                Ok(Ok(bytes)) => (bytes, 604800),
                _ => (None, 3600),
            };
        if delay == 3600 {
            operations::issue(
                &s.db,
                "Загрузка обложки",
                &id,
                "Ошибка Cover Art Archive. Повтор через час",
            )
            .await?;
        } else {
            sqlx::query("DELETE FROM operation_errors WHERE task='Загрузка обложки' AND item=?")
                .bind(&id)
                .execute(&s.db)
                .await?;
        }
        let mut tx = s.db.begin().await?;
        sqlx::query("INSERT OR REPLACE INTO release_art VALUES(?,?,unixepoch()+?)")
            .bind(id)
            .bind(&image)
            .bind(delay)
            .execute(&mut *tx)
            .await?;
        if image.is_some() {
            sqlx::query("UPDATE catalog_state SET version=version+1")
                .execute(&mut *tx)
                .await?;
        }
        tx.commit().await?;
        break;
    }
    Ok(())
}

pub async fn status(State(s): State<App>) -> Result<Json<Value>> {
    let enabled: bool = sqlx::query_scalar("SELECT enabled FROM enrichment")
        .fetch_one(&s.db)
        .await?;
    Ok(Json(
        json!({"enabled":enabled,"embeat":env::var_os("SIDEB_EMBEAT_DB").is_some(),"sources":s.providers.sources(),"paused":paused(&s.db).await?}),
    ))
}

#[derive(serde::Deserialize)]
pub struct Settings {
    enabled: bool,
}
pub async fn configure(State(s): State<App>, Json(data): Json<Settings>) -> Result<StatusCode> {
    sqlx::query("UPDATE enrichment SET enabled=?,retry_after=0")
        .bind(data.enabled)
        .execute(&s.db)
        .await?;
    Ok(StatusCode::NO_CONTENT)
}

async fn step(s: &App) -> anyhow::Result<u64> {
    let enabled: bool = sqlx::query_scalar("SELECT enabled FROM enrichment")
        .fetch_one(&s.db)
        .await?;
    if !enabled || *s.scan.lock().await == "running" {
        return Ok(3);
    }
    artwork(s).await?;
    let unavailable = paused(&s.db).await?;
    if !mesh::community::settings(s).await?.1
        && s.providers
            .sources()
            .iter()
            .all(|source| unavailable.iter().any(|n| n == source))
    {
        return Ok(10);
    }
    let Some(mut a) = next(&s.db).await? else {
        return Ok(10);
    };
    let (status, patches) = inspect(s, &mut a, &unavailable).await?;
    save(&s.db, &a, status, patches).await?;
    Ok(2)
}
pub async fn worker(s: App) {
    loop {
        let result = step(&s).await;
        let seconds = result.as_ref().copied().unwrap_or(30);
        operations::report(&s.db, "Метаданные", result.err()).await;
        sleep(Duration::from_secs(seconds)).await;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn equivalent_spelling_only() {
        assert!(same_title("Человек Загадка", "Человек-загадка"));
        assert!(same_title("Тёмная", "Темная"));
        assert!(!same_title("Темная", "Тёмная (live)"));
        assert!(!same_title("A-B", "AB"));
        assert!(!same_title("-", "—"));
    }
    fn edition() -> Edition {
        serde_json::from_value(json!({"release":"e926e858-d0d0-4636-8543-f79db4291d56","album":"Дом","albumArtist":"Группа",
        "albumArtistIds":"test","releaseGroup":"test","country":"RU","date":"2019","label":"","count":2,
        "tracks":(1..=2).map(|i|json!({"disc":"1","track":i.to_string(),"artist":"Группа","artistIds":"test","title":format!("Трек {i}"),"seconds":180,"recording":uuid::Uuid::new_v4().to_string()})).collect::<Vec<_>>()})).unwrap()
    }
    async fn database() -> SqlitePool {
        let db = SqlitePool::connect("sqlite::memory:").await.unwrap();
        catalog::init(&db).await.unwrap();
        sqlx::query("UPDATE enrichment SET enabled=1")
            .execute(&db)
            .await
            .unwrap();
        for n in 1..=2 {
            let tags = json!({"artist":"Группа","album":"Дом","date":"2019","title":format!("Трек {n}"),"track":format!("0{n}/2"),"duration":182.0,"genre":"Rock","cover":false});
            sqlx::query("INSERT INTO files(id,path,stamp,tags) VALUES(?,?,'initial',?)")
                .bind(n)
                .bind(n)
                .bind(tags.to_string())
                .execute(&db)
                .await
                .unwrap();
        }
        db
    }
    #[tokio::test]
    async fn album_lead_matches_without_losing_collaborators() -> anyhow::Result<()> {
        let db = database().await;
        sqlx::query("UPDATE files SET tags=json_set(tags,'$.artist','Группа;Гость','$.albumArtist','Группа','$.title',CASE id WHEN '1' THEN 'тройка мечей' ELSE tags->>'title' END)").execute(&db).await?;
        let a = next(&db).await?.unwrap();
        let mut e = edition();
        e.tracks[0].title = "тройка мечей".into();
        e.tracks[0].credits =
            serde_json::from_value(json!([{"name":"Группа","id":"deezer:1","featured":false}]))?;
        let patches = a.patches(&e).unwrap();
        e.tracks[0].artist = "Гость".into();
        e.tracks[0].credits.clear();
        assert!(a.patches(&e).is_none());
        e.tracks[0].artist = "Группа".into();
        e.tracks[0].seconds = 170.;
        assert!(a.patches(&e).is_none());
        save(&db, &a, "matched", patches).await?;
        let raw =
            sqlx::query_scalar::<_, String>("SELECT metadata FROM catalog_files WHERE id='1'")
                .fetch_one(&db)
                .await?;
        let track: Value = serde_json::from_str(&raw)?;
        assert_eq!(track["artist"], "Группа;Гость");
        assert!(track["credits"].is_null());
        assert_eq!(track["recording"], e.tracks[0].recording);
        Ok(())
    }

    #[tokio::test]
    async fn enrichment_keeps_pins_without_skipping_album() -> anyhow::Result<()> {
        let db = database().await;
        let mut tx = db.begin_with("BEGIN IMMEDIATE").await?;
        assert_eq!(
            metadata::write(
                &mut tx,
                "1",
                Some(0),
                "manual",
                &json!({"title":"Особое название","genre":""})
            )
            .await?,
            StatusCode::NO_CONTENT
        );
        tx.commit().await?;
        let a = next(&db).await?.unwrap();
        let patches = a.patches(&edition()).unwrap();
        save(&db, &a, "matched", patches).await?;
        let item: String = sqlx::query_scalar("SELECT metadata FROM catalog_files WHERE id='1'")
            .fetch_one(&db)
            .await?;
        let item: Value = serde_json::from_str(&item)?;
        assert_eq!(item["title"], "Особое название");
        assert_eq!(item["genre"], "");
        assert_eq!(item["recording"], "");
        assert_eq!(item["albumArtist"], "Группа");
        assert!(next(&db).await?.is_none());
        Ok(())
    }

    #[tokio::test]
    async fn numbered_compilations_keep_track_artists() -> anyhow::Result<()> {
        let db = SqlitePool::connect("sqlite::memory:").await?;
        catalog::init(&db).await?;
        sqlx::query("UPDATE enrichment SET enabled=1")
            .execute(&db)
            .await?;
        for folder in ["original", "copy", "duplicate"] {
            for (artist, number) in [("Otto Dix", "01"), ("Гребенщик", "02")] {
                let path = format!("/{folder}/{artist}.flac");
                let track = if folder == "duplicate" { "01" } else { number };
                let tags = json!({"album":"ГАФТ Cover Party","date":"2018","albumArtist":"","artist":artist,"track":track});
                sqlx::query("INSERT INTO files(id,path,stamp,tags) VALUES(?,?,'v1',?)")
                    .bind(&path)
                    .bind(&path)
                    .bind(tags.to_string())
                    .execute(&db)
                    .await?;
            }
        }
        let album = next(&db).await?.unwrap();
        assert_eq!(album.artist, "Разные исполнители");
        assert_eq!(album.files.len(), 2);
        let counts: (i64, i64) = sqlx::query_as(
            "SELECT count(DISTINCT edition),count(DISTINCT metadata->>'artist') FROM album_editions",
        ).fetch_one(&db).await?;
        assert_eq!(counts, (4, 2));
        Ok(())
    }

    #[tokio::test]
    async fn legacy_guest_tracks_and_saved_review() -> anyhow::Result<()> {
        let db = SqlitePool::connect("sqlite::memory:").await?;
        sqlx::raw_sql(include_str!("schema.sql"))
            .execute(&db)
            .await?;
        for (id, album, artist, release) in [
            ("1", "1+1=11", "Космонавтов Нет", ""),
            ("2", "1+1=11", "Космонавтов Нет Feat. Lil", ""),
            ("3", "1+1=11", "Космонавтов Нет ft. Пик", ""),
            ("4", "2rbina 2rista", "2rbina 2rista", "deezer:1"),
            ("5", "2rbina 2rista", "2rbina 2rista;2rbina 2rista", ""),
            ("6", "1+1=11", "Другой; Артист", ""),
        ] {
            sqlx::query("INSERT INTO files(id,path,stamp,tags) VALUES(?,?,'v1',?)")
                .bind(id)
                .bind(id)
                .bind(json!({"artist":artist,"album":album,"release":release}).to_string())
                .execute(&db)
                .await?;
        }
        catalog::init(&db).await?;
        sqlx::query("UPDATE enrichment SET enabled=1")
            .execute(&db)
            .await?;
        let mut a = next(&db).await?.unwrap();
        assert_eq!(a.artist, "Космонавтов Нет");
        assert_eq!(a.files.len(), 3);
        assert_eq!(a.files[1].1["artist"], "Космонавтов Нет Feat. Lil");
        a.details.push(
            json!({"source":"deezer","reason":"ambiguous","choices":[{"release":"deezer:2"}]}),
        );
        save(&db, &a, "review", vec![]).await?;
        catalog::init(&db).await?;
        assert_eq!(
            sqlx::query_scalar::<_, String>(
                "SELECT json_extract(details,'$[0].choices[0].release') FROM album_checks"
            )
            .fetch_one(&db)
            .await?,
            "deezer:2"
        );
        assert_eq!(
            sqlx::query_scalar::<_, i64>(
                "SELECT count(*) FROM album_editions WHERE edition='release:deezer:1'"
            )
            .fetch_one(&db)
            .await?,
            2
        );
        assert_eq!(
            sqlx::query_scalar::<_, i64>("SELECT count(DISTINCT edition) FROM album_editions")
                .fetch_one(&db)
                .await?,
            3
        );
        sqlx::query("INSERT INTO files(id,path,stamp,tags) SELECT '7','7',stamp,json_set(tags,'$.release','deezer:2') FROM files WHERE id='4'").execute(&db).await?;
        assert_eq!(
            sqlx::query_scalar::<_, i64>(
                "SELECT count(DISTINCT edition) FROM album_editions WHERE id IN ('4','5','7')"
            )
            .fetch_one(&db)
            .await?,
            3
        );
        Ok(())
    }

    #[tokio::test]
    async fn strict_match() {
        let db = database().await;
        let a = next(&db).await.unwrap().unwrap();
        assert!(a.candidate(&[edition(), edition()]).is_none());
        let mut e = edition();
        e.tracks[0].seconds = 170.;
        assert!(a.patches(&e).is_none());
        e.tracks[0].seconds = 180.;
        e.tracks[1].title.push_str(" (Live)");
        assert!(a.patches(&e).is_none());
        e.tracks.pop();
        assert!(a.patches(&e).is_none());
        let patches = a.patches(&edition()).unwrap();
        save(&db, &a, "matched", patches).await.unwrap();
        assert!(next(&db).await.unwrap().is_none());
        assert_eq!(sqlx::query_scalar::<_,i64>("SELECT count(*) FROM catalog_files WHERE json_extract(metadata,'$.source')='auto' AND json_extract(metadata,'$.genre')='Rock' AND json_extract(tags,'$.release') IS NULL").fetch_one(&db).await.unwrap(),2);
    }
    #[tokio::test]
    async fn stale_or_manual_changes_block_entire_album() {
        let db = database().await;
        let a = next(&db).await.unwrap().unwrap();
        save(&db, &a, "review", vec![]).await.unwrap();
        assert!(next(&db).await.unwrap().is_none());
        sqlx::query("UPDATE files SET stamp='updated' WHERE id='1'")
            .execute(&db)
            .await
            .unwrap();
        save(&db, &a, "matched", a.patches(&edition()).unwrap())
            .await
            .unwrap();
        let a = next(&db).await.unwrap().unwrap();
        sqlx::query("INSERT INTO revisions(file_id,provider,fields) VALUES('2','manual','{}')")
            .execute(&db)
            .await
            .unwrap();
        save(&db, &a, "matched", a.patches(&edition()).unwrap())
            .await
            .unwrap();
        assert_eq!(
            sqlx::query_scalar::<_, i64>("SELECT count(*) FROM revisions")
                .fetch_one(&db)
                .await
                .unwrap(),
            1
        );
        assert!(next(&db).await.unwrap().is_none());
    }
}

#[derive(serde::Deserialize)]
pub struct Undo {
    release: String,
    revisions: Vec<i64>,
}
// Preserve history and protect an explicitly reverted album from the worker.
pub async fn undo(State(s): State<App>, Json(mut body): Json<Undo>) -> Result<StatusCode> {
    let mut tx = s.db.begin_with("BEGIN IMMEDIATE").await?;
    let rows=sqlx::query_as::<_,(String,i64)>(
        "SELECT id,json_extract(metadata,'$.revision') FROM catalog_files
         WHERE json_extract(metadata,'$.release')=? AND (json_extract(metadata,'$.source')='auto'
         OR EXISTS(SELECT 1 FROM revision_layers l WHERE l.seq=(metadata->>'revision') AND l.provider='auto')) ORDER BY 2")
        .bind(body.release).fetch_all(&mut *tx).await?;
    body.revisions.sort_unstable();
    if rows.is_empty() || !rows.iter().map(|r| r.1).eq(body.revisions) {
        return Ok(StatusCode::CONFLICT);
    }
    for (id, revision) in rows {
        if metadata::write(&mut tx, &id, Some(revision), "reverted", &json!({})).await?
            != StatusCode::NO_CONTENT
        {
            return Ok(StatusCode::CONFLICT);
        }
    }
    tx.commit().await?;
    Ok(StatusCode::NO_CONTENT)
}
