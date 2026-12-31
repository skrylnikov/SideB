//! Only verified community candidates enter the playback registry.
//! The network supplies no hostname, path, tracker or playable URL.
use super::*;

struct Entry {
    offer: Offer,
    version: String,
    vector: Value,
    until: Instant,
    author: String,
}
static LIVE: LazyLock<Mutex<HashMap<String, Entry>>> = LazyLock::new(Default::default);

pub(super) async fn offered(id: &str, version: &str) -> Option<Offer> {
    let entries = LIVE.lock().await;
    let entry = entries.get(id)?;
    (entry.until > Instant::now() && entry.version == version).then(|| entry.offer.clone())
}

pub(crate) async fn cover(
    db: &sqlx::SqlitePool,
    id: &str,
    size: u16,
    headers: &axum::http::HeaderMap,
) -> Result<Response> {
    let (author, variant) = {
        let entries = LIVE.lock().await;
        let Some(entry) = entries.get(id).filter(|e| e.until > Instant::now()) else {
            return Ok(StatusCode::NOT_FOUND.into_response());
        };
        (entry.author.clone(), entry.offer.variants[0].clone())
    };
    if !allowed(db, &author).await? {
        return Ok(StatusCode::FORBIDDEN.into_response());
    }
    Ok(artwork::remote(&variant.hash, Some(&variant), size, headers).await)
}

pub(super) async fn allowed(db: &sqlx::SqlitePool, author: &str) -> Result<bool> {
    Ok(sqlx::query_scalar::<_, bool>(
        "SELECT receive AND NOT EXISTS(SELECT 1 FROM mesh_trust WHERE author=? AND policy='blocked')
         FROM mesh_sharing WHERE id=1",
    )
    .bind(author)
    .fetch_one(db)
    .await?)
}

pub(crate) async fn vector(id: &str) -> Option<(String, Value)> {
    let entries = LIVE.lock().await;
    let entry = entries.get(id)?;
    (entry.until > Instant::now() && !entry.vector.is_null())
        .then(|| (entry.author.clone(), entry.vector.clone()))
}

pub(crate) async fn register(hit: &Value, seed: &str) -> Option<Value> {
    let author = hit["author"].as_str()?;
    let publication = hit["id"].as_str()?;
    let id = document("mesh", &format!("{author}:{publication}"));
    let mut entries = LIVE.lock().await;
    entries.retain(|_, v| v.until > Instant::now());
    let torrent = &hit["appearance"]["torrent"];
    if torrent.is_null() {
        entries.remove(&id);
        return None;
    }
    if seed == id || (!seed.is_empty() && hit["vector"].as_array()?.len() != 512) {
        return None;
    }
    let card = &hit["card"];
    let raw = serde_json::to_string(&torrent["variants"]).ok()?;
    let offer = Offer::parse(&json!({"fields":{"title":card["title"],"variants":raw}}))?;
    if offer.variants.len() != torrent["variants"].as_array()?.len() {
        return None;
    }
    // This identifies the list, not the file. The playback request supplies the profile.
    let version = format!("{}-0", pin_key(&raw));
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .ok()?
        .as_millis() as u64;
    let ttl = hit["revision"]
        .as_u64()?
        .checked_add(86400000)?
        .checked_sub(now)?
        .min(3600000);
    if ttl == 0 || (entries.len() >= 1024 && !entries.contains_key(&id)) {
        return None;
    }
    let number = |v: &Value| v.as_u64().filter(|n| *n > 0).map(|n| n.to_string());
    let track = json!({
        "id":id,"meshVersion":version,"format":"Torrent v2","variants":offer.variants,
        "origin":"SiftMesh","title":card["title"],"artist":card["artist"],
        "cover":true,"artworkHash":offer.variants[0].hash,
        "album":card["album"].as_str().unwrap_or_default(),"duration":0,
        "date":number(&card["year"]), "disc":number(&hit["appearance"]["disc"]),
        "track":number(&hit["appearance"]["track"])
    });
    let vector = if seed.is_empty() {
        entries
            .get(&id)
            .filter(|old| old.version == version)
            .map(|old| old.vector.clone())
            .unwrap_or_default()
    } else {
        hit["vector"].clone()
    };
    entries.insert(
        id,
        Entry {
            offer,
            version,
            vector,
            until: Instant::now() + Duration::from_millis(ttl),
            author: author.into(),
        },
    );
    Some(track)
}

#[tokio::test]
async fn only_signed_candidate_shape_can_be_played() {
    let mut hit = json!({"author":"example","id":"pub","revision":std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_millis() as u64,
 "card":{"artist":"A","album":"B","title":"C"},"vector":vec![0.5;512],"appearance":{}});
    assert!(register(&hit, "local").await.is_none());
    hit["appearance"]["torrent"] = json!({"variants":[
        {"hash":"a".repeat(64),"index":3,"format":"flac","rate":0,"original":true,"bytes":30000},
        {"hash":"a".repeat(64),"index":4,"format":"opus","rate":160,"original":false,"bytes":12000},
        {"hash":"a".repeat(64),"index":5,"format":"opus","rate":64,"original":false,"bytes":5000}]});
    hit["card"]["year"] = json!(2021);
    hit["appearance"]["disc"] = json!(2);
    hit["appearance"]["track"] = json!(11);
    let track = register(&hit, "local").await.unwrap();
    assert_eq!(track["cover"], true);
    assert_eq!(track["artworkHash"], "a".repeat(64));
    assert_eq!(track["date"], "2021");
    assert_eq!(track["disc"], "2");
    assert_eq!(track["track"], "11");
    let id = track["id"].as_str().unwrap();
    let db = sqlx::SqlitePool::connect("sqlite::memory:").await.unwrap();
    catalog::init(&db).await.unwrap();
    assert_eq!(
        cover(&db, id, 640, &axum::http::HeaderMap::new())
            .await
            .unwrap()
            .status(),
        StatusCode::FORBIDDEN
    );
    sqlx::query(
        "UPDATE mesh_sharing SET receive=1; INSERT INTO mesh_trust VALUES('example','blocked')",
    )
    .execute(&db)
    .await
    .unwrap();
    assert_eq!(
        cover(&db, id, 640, &axum::http::HeaderMap::new())
            .await
            .unwrap()
            .status(),
        StatusCode::FORBIDDEN
    );
    let version = track["meshVersion"].as_str().unwrap();
    let offer = offered(id, version).await.unwrap();
    let dir = tempfile::tempdir().unwrap();
    assert_eq!(track["variants"].as_array().unwrap().len(), 3);
    for v in &offer.variants {
        let file =
            std::fs::File::create(dir.path().join(format!("{}.{}", v.key(id), v.format))).unwrap();
        file.set_len(v.bytes as u64).unwrap();
    }
    for (rate, index) in [(0, 3), (160, 4), (64, 5)] {
        let ranked = offer.ranked(dir.path(), id, rate, false);
        assert_eq!(ranked[0].index, index);
        let chosen = choose(dir.path(), id, &ranked, false).await.unwrap();
        assert_eq!(chosen.index, index);
        let pinned = chosen.version();
        assert_eq!(
            offer
                .variants
                .iter()
                .find(|v| v.version() == pinned)
                .unwrap()
                .index,
            index
        );
    }
    assert!(offered(id, "wrong").await.is_none());
    assert!(register(&hit, id).await.is_none());
    assert!(vector(id).await.is_some());
    hit["vector"] = Value::Null;
    assert!(register(&hit, "").await.is_some());
    assert!(vector(id).await.is_some());
    hit["appearance"]["torrent"] = Value::Null;
    assert!(register(&hit, "local").await.is_none());
    assert!(offered(id, version).await.is_none());
    assert_eq!(
        cover(&db, id, 640, &axum::http::HeaderMap::new())
            .await
            .unwrap()
            .status(),
        StatusCode::NOT_FOUND
    );
}
