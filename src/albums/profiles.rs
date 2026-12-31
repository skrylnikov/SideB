// Provider metadata stays local. portraits handles publication of the photo.
use super::*;
use crate::{artists, providers::Providers};
use regex::Regex;
use reqwest::{Client as Http, RequestBuilder};
use sqlx::SqlitePool;

const API: &str = "https://www.wikidata.org/w/api.php";

fn backoff(status: StatusCode, retry_after: Option<&str>) -> Option<Duration> {
    matches!(
        status,
        StatusCode::TOO_MANY_REQUESTS | StatusCode::SERVICE_UNAVAILABLE
    )
    .then(|| {
        Duration::from_secs(
            retry_after
                .and_then(|s| s.parse().ok())
                .unwrap_or(90)
                .clamp(60, 86400),
        )
    })
}

async fn read(request: RequestBuilder, limit: usize) -> Result<Vec<u8>> {
    let response = request.send().await.map_err(reqwest::Error::without_url)?;
    let status = response.status();
    if let Some(wait) = backoff(
        status,
        response
            .headers()
            .get("retry-after")
            .and_then(|v| v.to_str().ok()),
    ) {
        // All artists share this single worker. Let the provider recover before the next name.
        drop(response);
        tokio::time::sleep(wait).await;
        anyhow::bail!("Artist provider returned {status}");
    }
    let mut response = response
        .error_for_status()
        .map_err(reqwest::Error::without_url)?;
    ensure!(response.status().is_success(), "unexpected redirect");
    let mut bytes = vec![];
    while let Some(chunk) = response.chunk().await? {
        ensure!(
            bytes.len() + chunk.len() <= limit,
            "oversized artist response"
        );
        bytes.extend_from_slice(&chunk);
    }
    Ok(bytes)
}

async fn wiki(client: &Http, params: &[(&str, &str)]) -> Result<Value> {
    // One artist can trigger three Wikidata requests, including the group roster.
    tokio::time::sleep(Duration::from_secs(7)).await;
    let request = client.get(API).query(&[("format", "json")]).query(params);
    let response: Value = serde_json::from_slice(&read(request, 5 << 20).await?)?;
    if let Some(error) = response.get("error") {
        if error["code"] == "cirrussearch-too-busy-error" {
            tokio::time::sleep(Duration::from_secs(60)).await;
        }
        anyhow::bail!("Wikidata API error: {}", error["code"]);
    }
    Ok(response)
}

fn qid(id: &str) -> bool {
    id.strip_prefix('Q').is_some_and(number)
}

fn number(id: &str) -> bool {
    id.parse::<u64>().is_ok_and(|n| n > 0) && id.bytes().all(|c| c.is_ascii_digit())
}

fn claims<'a>(item: &'a Value, prop: &str) -> impl Iterator<Item = &'a str> {
    item["claims"][prop]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|s| s["rank"] != "deprecated")
        .filter_map(|s| {
            let v = &s["mainsnak"]["datavalue"]["value"];
            v.as_str().or_else(|| v["id"].as_str())
        })
}

fn label<'a>(item: &'a Value, field: &str) -> &'a str {
    let values = &item[field];
    values["ru"]["value"]
        .as_str()
        .or_else(|| values["en"]["value"].as_str())
        .unwrap_or_default()
}

fn matches_artist(item: &Value, key: &str) -> bool {
    if let Some(id) = key.strip_prefix("id:") {
        let (prop, value) = if let Some(id) = id.strip_prefix("deezer:") {
            ("P2722", id)
        } else if let Some(id) = id.strip_prefix("itunes:") {
            ("P2850", id)
        } else {
            ("P434", id)
        };
        return !value.is_empty() && claims(item, prop).any(|s| s.eq_ignore_ascii_case(value));
    }
    // A name alone needs both an exact label and evidence of a musical artist.
    claims(item, "P31")
        .any(|s| matches!(s, "Q5" | "Q215380" | "Q2088357" | "Q5741069" | "Q9212979"))
        && ["P434", "P1553", "P2722", "P2850", "P1902"]
            .iter()
            .any(|p| claims(item, p).next().is_some())
        && ["ru", "en"].iter().any(|lang| {
            item["labels"][lang]["value"]
                .as_str()
                .is_some_and(|s| key.strip_prefix("name:") == Some(artists::key(s).as_str()))
        })
}

async fn lookup(client: &Http, key: &str, name: &str) -> Result<Option<Value>> {
    let response = wiki(
        client,
        &[
            ("action", "wbsearchentities"),
            ("language", "ru"),
            ("search", name),
            ("limit", "8"),
        ],
    )
    .await?;
    let hits = response["search"]
        .as_array()
        .context("missing Wikidata results")?;
    if hits.is_empty() || (key.starts_with("name:") && response.get("search-continue").is_some()) {
        return Ok(None);
    }
    let ids = hits
        .iter()
        .filter_map(|v| v["id"].as_str())
        .filter(|id| qid(id))
        .collect::<Vec<_>>()
        .join("|");
    let data = wiki(
        client,
        &[
            ("action", "wbgetentities"),
            ("ids", &ids),
            ("languages", "ru|en"),
            ("props", "labels|descriptions|claims|sitelinks"),
            ("sitefilter", "ruwiki|enwiki"),
        ],
    )
    .await?;
    let mut found = data["entities"]
        .as_object()
        .context("missing entities")?
        .iter()
        .filter(|(id, item)| qid(id) && matches_artist(item, key));
    let Some((id, item)) = found.next() else {
        return Ok(None);
    };
    if found.next().is_some() {
        return Ok(None);
    }
    let mut members = vec![];
    let people = claims(item, "P527")
        .filter(|id| qid(id))
        .take(32)
        .collect::<Vec<_>>();
    if !people.is_empty() {
        let data = wiki(
            client,
            &[
                ("action", "wbgetentities"),
                ("ids", &people.join("|")),
                ("props", "labels|claims"),
                ("languages", "ru|en"),
            ],
        )
        .await?;
        for person in people {
            let entity = &data["entities"][person];
            let name = label(entity, "labels");
            if !name.is_empty() && claims(entity, "P31").any(|c| c == "Q5") {
                members.push(json!({"id":person,"name":name}));
            }
        }
    }
    let mut ids = claims(item, "P1553").filter(|id| number(id));
    let mut deezer = claims(item, "P2722").filter(|id| number(id));
    let deezer = deezer.next().filter(|_| deezer.next().is_none());
    let yandex = ids.next().filter(|_| ids.next().is_none());
    Ok(Some(
        json!({"id":id, "description":label(item,"descriptions"),"members":members,
        "article":item["sitelinks"]["ruwiki"]["title"],"yandex":yandex,"deezer":deezer}),
    ))
}

fn biography(page: &Value, id: &str) -> Option<String> {
    if !qid(id) || page["pageprops"]["wikibase_item"] != id {
        return None;
    }
    let text = page["extract"].as_str()?.trim();
    (!text.is_empty()).then(|| text.chars().take(700).collect())
}

fn top_tracks(data: &Value, artist: u64) -> Vec<Value> {
    data["data"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|t| {
            if t["artist"]["id"].as_u64()? != artist {
                return None;
            }
            let title = t["title"].as_str()?;
            if title.is_empty() || title.len() > 512 {
                return None;
            }
            Some(json!({"key":format!("deezer:{}", t["id"].as_u64()?),
            "title":title,"duration":t["duration"].as_u64()?}))
        })
        .take(100)
        .collect()
}

async fn metadata(request: RequestBuilder) -> Result<Value> {
    Ok(serde_json::from_slice(&read(request, 2 << 20).await?)?)
}

// Only metadata is cached. Never retain provider preview or streaming links.
async fn details(client: &Http, key: &str, profile: &Value) -> Value {
    let mut result = json!({});
    if let Some(title) = profile["article"].as_str()
        && !title.contains('|')
        && let Ok(data) = metadata(client.get("https://ru.wikipedia.org/w/api.php").query(&[
            ("action", "query"),
            ("prop", "extracts|pageprops"),
            ("ppprop", "wikibase_item"),
            ("exintro", "1"),
            ("explaintext", "1"),
            ("exchars", "650"),
            ("format", "json"),
            ("formatversion", "2"),
            ("titles", title),
        ]))
        .await
        && let Some(text) = biography(
            &data["query"]["pages"][0],
            profile["id"].as_str().unwrap_or(""),
        )
    {
        result["bio"] = json!(text);
    }
    if let Some(id) = key
        .strip_prefix("id:deezer:")
        .or_else(|| profile["deezer"].as_str())
        .filter(|s| number(s))
    {
        let base = format!("https://api.deezer.com/artist/{id}");
        if let Ok(data) = metadata(client.get(format!("{base}/top?limit=100"))).await {
            result["top"] = json!(top_tracks(&data, id.parse().unwrap()));
        }
        if let Ok(data) = metadata(client.get(format!("{base}/albums?limit=100"))).await
            && let Some(albums) = data["data"].as_array()
        {
            let mut dates = serde_json::Map::new();
            for album in albums.iter().take(100) {
                if let (Some(name), Some(date)) =
                    (album["title"].as_str(), album["release_date"].as_str())
                    && !name.is_empty()
                    && name.len() <= 512
                    && date.len() == 10
                    && date.bytes().enumerate().all(|(i, c)| {
                        if matches!(i, 4 | 7) {
                            c == b'-'
                        } else {
                            c.is_ascii_digit()
                        }
                    })
                {
                    dates
                        .entry(name)
                        .and_modify(|v| *v = Value::Null)
                        .or_insert(json!(date));
                }
            }
            dates.retain(|_, v| !v.is_null());
            result["dates"] = Value::Object(dates);
        }
    }
    result
}

#[test]
fn artist_metadata_requires_matching_provider_ids() {
    let page = json!({"pageprops":{"wikibase_item":"Q1"},"extract":"Группа"});
    assert_eq!(biography(&page, "Q1").as_deref(), Some("Группа"));
    assert_eq!(biography(&page, "Q2"), None);
    let list = json!({"data":[{"artist":{"id":2},"id":4,"title":"Other","duration":5},
        {"artist":{"id":1},"id":7,"title":"Song","duration":42,"preview":"private"}]});
    assert_eq!(
        top_tracks(&list, 1),
        vec![json!({"key":"deezer:7","title":"Song","duration":42})]
    );
}

fn preview(html: &str, name: &str) -> Result<String> {
    static TITLE: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r#"<meta property="og:title" content="([^"]+)""#).unwrap());
    static PHOTO: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r#"<meta property="og:image" content="(https://music-avatars\.music\.yandex\.net/get-music-content/[a-zA-Z0-9._/-]+/m[0-9]+x[0-9]+)""#).unwrap()
    });
    let title = TITLE.captures(html).context("missing artist title")?;
    ensure!(
        artists::key(&title[1].replace("&amp;", "&")) == artists::key(name),
        "different artist"
    );
    Ok(PHOTO.captures(html).context("missing artist preview")?[1].to_owned())
}

async fn pictures(data: &[u8]) -> Result<(Vec<u8>, Vec<u8>)> {
    let tmp = tempfile::tempdir()?;
    let photo = tmp.path().join("photo.jxl");
    let thumb = tmp.path().join("thumb.jxl");
    let frame = portraits::render(data, &photo, false, false).await?;
    portraits::render(&frame, &thumb, false, true).await?;
    Ok((fs::read(photo).await?, fs::read(thumb).await?))
}

async fn download(client: &Http, name: &str, id: &str) -> Result<(Vec<u8>, Vec<u8>)> {
    let page = read(
        client.get(format!("https://music.yandex.ru/artist/{id}")),
        2 << 20,
    )
    .await?;
    let url = preview(std::str::from_utf8(&page)?, name)?;
    let data = read(client.get(url), 10 << 20).await?;
    timeout(Duration::from_secs(30), pictures(&data)).await?
}

// Native clients open one artist at a time and need not sync every biography on startup.
#[derive(serde::Deserialize)]
pub struct CardQuery {
    artist: String,
}

pub async fn card(
    State(s): State<App>,
    axum::extract::Query(query): axum::extract::Query<CardQuery>,
) -> crate::Result<Json<Value>> {
    let (id, raw, hash, latest) = sqlx::query_as::<_, (Option<i64>, Option<String>, Option<String>,Option<String>)>(
        "SELECT p.id,p.profile,a.hash,json_extract(a.manifest,'$.photos[#-1]') FROM (SELECT ? AS artist) q
         LEFT JOIN artist_profiles p USING(artist) LEFT JOIN artist_seeds a USING(artist)",
    )
    .bind(query.artist)
    .fetch_one(&s.db)
    .await?;
    let mut info: Value = serde_json::from_str(raw.as_deref().unwrap_or("{}"))?;
    if info["photo"] == true {
        info["revision"] = json!(id);
    }
    if let Some(latest) = latest {
        info["hash"] = json!(hash);
        info["latest"] = json!(latest);
    }
    Ok(Json(info))
}

pub async fn image(
    State(s): State<App>,
    Param((id, file)): Param<(i64, String)>,
    headers: axum::http::HeaderMap,
) -> crate::Result<Response> {
    let sql = match file.as_str() {
        "thumb.jxl" => "SELECT thumb FROM artist_profiles WHERE id=? AND thumb IS NOT NULL",
        "photo.jxl" => "SELECT photo FROM artist_profiles WHERE id=? AND photo IS NOT NULL",
        _ => return Ok(StatusCode::NOT_FOUND.into_response()),
    };
    let Some(bytes) = sqlx::query_scalar::<_, Vec<u8>>(sql)
        .bind(id)
        .fetch_optional(&s.db)
        .await?
    else {
        return Ok(StatusCode::NOT_FOUND.into_response());
    };
    Ok(artwork::Image::new(bytes.into()).response(&headers).await?)
}

pub(super) fn candidates(tracks: &[Value]) -> Vec<(String, String)> {
    let mut names = HashMap::new();
    let mut ambiguous = HashSet::new();
    for t in tracks {
        if matches!(t["artistSource"].as_str(), Some("manual" | "track"))
            || !t["pathSources"]["artist"].is_null()
        {
            continue;
        }
        for artist in t["artists"].as_array().into_iter().flatten() {
            let (Some(key), Some(name)) = (artist["key"].as_str(), artist["name"].as_str()) else {
                continue;
            };
            if name.is_empty()
                || name.len() > 200
                || name.contains(['/', '\\'])
                || name.contains(char::is_control)
            {
                continue;
            }
            if key.starts_with("id:") {
                ambiguous.insert(format!("name:{}", artists::key(name)));
            }
            let entry = names.entry(key).or_insert((name, 0usize));
            entry.1 += 1;
        }
    }
    let mut rows: Vec<_> = names
        .into_iter()
        .filter(|(k, _)| !ambiguous.contains(*k))
        .collect();
    rows.sort_unstable_by_key(|(key, (_, n))| (std::cmp::Reverse(*n), *key));
    rows.into_iter()
        .map(|(key, (name, _))| (key.to_owned(), name.to_owned()))
        .collect()
}

async fn due(db: &SqlitePool) -> Result<Vec<(String, String)>> {
    let mut tx = db.begin().await?;
    let tracks = artists::collection(&mut tx).await?;
    let cached: HashSet<String> =
        sqlx::query_scalar("SELECT artist FROM artist_profiles WHERE retry_after>unixepoch()")
            .fetch_all(&mut *tx)
            .await?
            .into_iter()
            .collect();
    tx.commit().await?;
    Ok(candidates(&tracks)
        .into_iter()
        .filter(|(key, _)| !cached.contains(key))
        .collect())
}

async fn save(
    db: &SqlitePool,
    key: &str,
    profile: Option<Value>,
    photos: Option<(Vec<u8>, Vec<u8>)>,
    retry: i64,
) -> Result<()> {
    let mut tx = db.begin_with("BEGIN IMMEDIATE").await?;
    if !sqlx::query_scalar::<_, bool>("SELECT enabled FROM enrichment")
        .fetch_one(&mut *tx)
        .await?
    {
        return Ok(());
    }
    // Preserve the last successful lookup on provider or conversion failures.
    let has_photo = sqlx::query_scalar::<_, bool>(
        "SELECT photo IS NOT NULL FROM artist_profiles WHERE artist=?",
    )
    .bind(key)
    .fetch_optional(&mut *tx)
    .await?
    .unwrap_or(false);
    if let Some(mut profile) = profile
        && (photos.is_some() || !has_photo)
    {
        profile["photo"] = json!(photos.is_some());
        if let Some((photo, _)) = &photos {
            profile["photoHash"] = json!(hex::encode(Sha256::digest(photo)));
            profile["thumbSize"] = json!(portraits::THUMB);
        }
        let (photo, thumb) = photos.unzip();
        sqlx::query(
            "INSERT OR REPLACE INTO artist_profiles(artist,profile,photo,thumb,retry_after)
            VALUES(?,?,?,?,unixepoch()+?)",
        )
        .bind(key)
        .bind(profile.to_string())
        .bind(photo)
        .bind(thumb)
        .bind(retry)
        .execute(&mut *tx)
        .await?;
    } else {
        sqlx::query(
            "INSERT INTO artist_profiles(artist,retry_after) VALUES(?,unixepoch()+?)
            ON CONFLICT(artist) DO UPDATE SET retry_after=excluded.retry_after",
        )
        .bind(key)
        .bind(retry)
        .execute(&mut *tx)
        .await?;
    }
    tx.commit().await?;
    Ok(())
}

async fn update(s: &App, client: &Http, key: &str, name: &str) -> Result<()> {
    let mut profile = None;
    let mut photos = None;
    let result: Result<i64> = async {
        profile = lookup(client, key, name).await?;
        let Some(info) = &mut profile else {
            return Ok(86400);
        };
        info["details"] = details(client, key, info).await;
        if let Some(id) = info["yandex"].as_str() {
            photos = Some(download(client, name, id).await?);
        }
        Ok(7 * 86400)
    }
    .await;
    save(
        &s.db,
        key,
        profile,
        photos,
        result.as_ref().copied().unwrap_or(3600),
    )
    .await?;
    result.map(|_| ())
}

async fn active(s: &App) -> Result<Option<i64>> {
    if *s.scan.lock().await == "running" {
        return Ok(None);
    }
    Ok(sqlx::query_scalar(
        "SELECT version FROM recording_state WHERE (SELECT enabled FROM enrichment)",
    )
    .fetch_optional(&s.db)
    .await?)
}

async fn batch(s: &App, last: &mut Option<(i64, Instant)>) -> Result<()> {
    let Some(version) = active(s).await? else {
        return Ok(());
    };
    if last.is_some_and(|(v, at)| v == version && at.elapsed() < Duration::from_secs(900)) {
        return Ok(());
    }
    let client = Providers::client()?;
    // Fill existing cards once without repeating Wikidata or converting their photos.
    let cached = sqlx::query_as::<_, (i64,String,String)>(
        "SELECT id,artist,profile FROM artist_profiles WHERE profile IS NOT NULL AND profile->'details' IS NULL
         AND retry_after>unixepoch() ORDER BY photo IS NULL,id")
        .fetch_all(&s.db).await?;
    for (id, key, raw) in cached {
        if active(s).await? != Some(version) {
            return Ok(());
        }
        let extra = details(&client, &key, &serde_json::from_str(&raw)?).await;
        sqlx::query("INSERT OR REPLACE INTO artist_profiles(artist,profile,photo,thumb,retry_after)
            SELECT artist,json_set(profile,'$.details',json(?)),photo,thumb,retry_after FROM artist_profiles
            WHERE id=? AND (SELECT enabled FROM enrichment)")
            .bind(extra.to_string()).bind(id).execute(&s.db).await?;
        tokio::time::sleep(Duration::from_secs(2)).await;
    }
    for (key, name) in due(&s.db).await? {
        if active(s).await? != Some(version) {
            return Ok(());
        }
        let result = update(s, &client, &key, &name).await;
        operations::report(&s.db, "Карточки исполнителей", result.err()).await;
    }
    *last = Some((version, Instant::now()));
    Ok(())
}

// Rebuild smaller previews from the local full image, without a provider request.
pub(super) async fn upgrade_previews(db: &SqlitePool) -> Result<()> {
    let ids = sqlx::query_scalar::<_, i64>(
        "SELECT id FROM artist_profiles WHERE photo IS NOT NULL AND coalesce(profile->>'thumbSize',0) < ?",
    )
    .bind(portraits::THUMB)
    .fetch_all(db)
    .await?;
    for id in ids {
        let Some(photo) =
            sqlx::query_scalar::<_, Vec<u8>>("SELECT photo FROM artist_profiles WHERE id=?")
                .bind(id)
                .fetch_optional(db)
                .await?
        else {
            continue;
        };
        let build = async {
            let tmp = tempfile::tempdir()?;
            let path = tmp.path().join("thumb.jxl");
            let png = artwork::decode(&photo, 1600 * 1600).await?;
            portraits::render(&png, &path, false, true).await?;
            Ok::<_, anyhow::Error>(fs::read(path).await?)
        };
        let thumb = match timeout(Duration::from_secs(30), build).await {
            Ok(Ok(bytes)) => bytes,
            error => {
                eprintln!("artist preview {id}: {error:?}");
                continue;
            }
        };
        sqlx::query(
            "INSERT OR REPLACE INTO artist_profiles(artist,profile,photo,thumb,retry_after)
            SELECT artist,json_set(profile,'$.thumbSize',?,'$.photoHash',?),photo,?,retry_after
            FROM artist_profiles WHERE id=?",
        )
        .bind(portraits::THUMB)
        .bind(hex::encode(Sha256::digest(&photo)))
        .bind(thumb)
        .bind(id)
        .execute(db)
        .await?;
    }
    Ok(())
}

pub async fn worker(s: App) {
    if let Err(e) = upgrade_previews(&s.db).await {
        eprintln!("artist previews: {e:#}");
    }
    let mut last = None;
    loop {
        let result = batch(&s, &mut last).await;
        if let Err(e) = result {
            operations::report(&s.db, "Карточки исполнителей", Some(e)).await;
        }
        tokio::time::sleep(Duration::from_secs(20)).await;
    }
}

#[tokio::test]
#[ignore = "uses public Wikidata and Yandex Music artist pages"]
async fn shortparis() -> Result<()> {
    let client = Providers::client()?;
    let profile = lookup(&client, "id:deezer:8342562", "Shortparis")
        .await?
        .context("no match")?;
    assert_eq!(profile["id"], "Q60853654");
    assert_eq!(profile["yandex"], "3836355");
    let (photo, thumb) = download(&client, "Shortparis", "3836355").await?;
    eprintln!(
        "{} members, photo {} B, avatar {} B",
        profile["members"].as_array().unwrap().len(),
        photo.len(),
        thumb.len()
    );
    Ok(())
}

#[test]
fn shared_provider_cooldown() {
    assert_eq!(backoff(StatusCode::OK, None), None);
    assert_eq!(
        backoff(StatusCode::TOO_MANY_REQUESTS, Some("132")),
        Some(Duration::from_secs(132))
    );
    assert_eq!(
        backoff(StatusCode::TOO_MANY_REQUESTS, None),
        Some(Duration::from_secs(90))
    );
    assert_eq!(
        backoff(StatusCode::SERVICE_UNAVAILABLE, Some("0")),
        Some(Duration::from_secs(60))
    );
}

#[test]
fn matching_and_privacy() {
    let artist = json!({"labels":{"ru":{"value":"Группа"}},"claims":{
        "P31":[{"mainsnak":{"datavalue":{"value":{"id":"Q215380"}}}}],
        "P2722":[{"mainsnak":{"datavalue":{"value":"7"}}},{"rank":"deprecated","mainsnak":{"datavalue":{"value":"8"}}}]
    }});
    assert!(matches_artist(&artist, "name:группа"));
    assert!(matches_artist(&artist, "id:deezer:7"));
    assert!(!matches_artist(&artist, "id:itunes:7"));
    assert!(!matches_artist(&artist, "id:deezer:8"));
    assert!(!matches_artist(&artist, "name:груп"));
    let tracks = [
        json!({"artists":[{"name":"Private","key":"name:private"}],"artistSource":"track"}),
        json!({"artists":[{"name":"Secret","key":"name:secret"}],"pathSources":{"artist":"folder"}}),
        json!({"artists":[{"name":"Группа","key":"name:группа"},{"name":"Группа","key":"id:deezer:7"}]}),
    ];
    assert_eq!(
        candidates(&tracks),
        [("id:deezer:7".into(), "Группа".into())]
    );
}

#[test]
fn only_artist_preview() {
    let html = r#"<meta property="og:title" content="Group"/><meta property="og:image" content="https://music-avatars.music.yandex.net/get-music-content/123/key/m1000x1000"/>"#;
    assert!(preview(html, "group").unwrap().ends_with("/m1000x1000"));
    assert!(preview(html, "other").is_err());
    assert!(preview(&html.replace("yandex.net", "yandex.net.invalid"), "group").is_err());
    assert!(preview(&html.replace("m1000x1000", "orig"), "group").is_err());
}

#[tokio::test]
async fn refresh_keeps_public_gallery_separate() -> Result<()> {
    let tmp = tempfile::tempdir()?;
    let s = crate::jobs::test_app(tmp.path(), vec![]).await?;
    let db = &s.db;
    sqlx::query(
        "INSERT INTO files(id,path,stamp,tags) VALUES('t','track','1','{\"artist\":\"Group\"}')",
    )
    .execute(db)
    .await?;
    let key = "name:group";
    let profile = Some(json!({"id":"Q1","members":[]}));
    assert!(active(&s).await?.is_none());
    save(db, key, profile.clone(), None, 3600).await?;
    assert_eq!(
        sqlx::query_scalar::<_, i64>("SELECT count(*) FROM artist_profiles")
            .fetch_one(db)
            .await?,
        0
    );
    sqlx::query("UPDATE enrichment SET enabled=1")
        .execute(db)
        .await?;
    assert_eq!(due(db).await?, [(key.into(), "Group".into())]);
    let version = active(&s).await?;
    let catalog: i64 = sqlx::query_scalar("SELECT version FROM catalog_state")
        .fetch_one(db)
        .await?;
    save(db, key, profile.clone(), Some((vec![1], vec![2])), 86400).await?;
    assert!(due(db).await?.is_empty());
    save(db, key, None, None, 3600).await?;
    save(db, key, profile.clone(), None, 3600).await?;
    let row =
        sqlx::query_as::<_, (i64, Vec<u8>, Vec<u8>)>("SELECT id,photo,thumb FROM artist_profiles")
            .fetch_one(db)
            .await?;
    assert_eq!(row, (1, vec![1], vec![2]));
    let Json(info) = card(
        State(s.clone()),
        axum::extract::Query(CardQuery { artist: key.into() }),
    )
    .await
    .map_err(|e| e.0)?;
    assert_eq!(info["revision"], 1);
    assert!(info["hash"].is_null());
    assert_eq!(active(&s).await?, version);
    assert_eq!(
        sqlx::query_scalar::<_, i64>("SELECT count(*) FROM artist_seeds")
            .fetch_one(db)
            .await?,
        0
    );
    for after in [0, 1] {
        let query = serde_json::from_value(json!({"version":catalog,"profiles":after}))?;
        let Json(data) = catalog::list(State(s.clone()), axum::extract::Query(query))
            .await
            .map_err(|e| e.0)?;
        assert!(data.get("tracks").is_none());
        assert_eq!(data["profiles"].as_array().unwrap().len(), 1 - after);
        if after == 0 {
            assert_eq!(data["profiles"][0]["info"]["photo"], true);
        }
    }
    sqlx::query("UPDATE artist_profiles SET retry_after=0")
        .execute(db)
        .await?;
    assert_eq!(due(db).await?.len(), 1);
    save(db, key, profile, Some((vec![3], vec![4])), 86400).await?;
    assert!(
        sqlx::query_scalar::<_, i64>("SELECT id FROM artist_profiles")
            .fetch_one(db)
            .await?
            > 1
    );
    Ok(())
}
