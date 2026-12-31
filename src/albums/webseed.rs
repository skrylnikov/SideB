use super::*;
use base64::{Engine as _, engine::general_purpose::STANDARD};

// The URL grants access only to one already published album, never to the API.
static TICKETS: LazyLock<Mutex<HashMap<String, (String, Instant)>>> =
    LazyLock::new(Default::default);
const TTL: Duration = Duration::from_secs(900);

pub async fn manifest(State(s): State<App>, Param(hash): Param<String>) -> Response {
    let raw = sqlx::query_scalar::<_, Vec<u8>>(
        "SELECT metainfo FROM album_metainfo JOIN album_seeds USING(hash) WHERE hash=? AND ready=1",
    )
    .bind(&hash)
    .fetch_optional(&s.db)
    .await;
    let raw = match raw {
        Ok(Some(raw)) => raw,
        Ok(None) => return StatusCode::NOT_FOUND.into_response(),
        Err(_) => return StatusCode::INTERNAL_SERVER_ERROR.into_response(),
    };
    let mut tickets = TICKETS.lock().await;
    tickets.retain(|_, (_, issued)| issued.elapsed() < TTL);
    if tickets.len() >= 4096 {
        return StatusCode::TOO_MANY_REQUESTS.into_response();
    }
    let ticket = uuid::Uuid::new_v4().to_string();
    tickets.insert(ticket.clone(), (hash, Instant::now()));
    (
        [("cache-control", "no-store")],
        Json(json!({"ticket":ticket,"metainfo":STANDARD.encode(raw)})),
    )
        .into_response()
}

pub async fn file(Param((ticket, name)): Param<(String, String)>, req: Request) -> Response {
    let Some((hash, issued)) = TICKETS.lock().await.get(&ticket).cloned() else {
        return StatusCode::NOT_FOUND.into_response();
    };
    if issued.elapsed() >= TTL {
        return StatusCode::NOT_FOUND.into_response();
    }
    let manager = SEEDS.read().await;
    let active = manager.active.lock().await;
    let Some(album) = active.get(&hash) else {
        return StatusCode::NOT_FOUND.into_response();
    };
    if !album
        .variants
        .iter()
        .flatten()
        .any(|v| v.format == "opus" && name == format!("{:04}.opus", v.index))
    {
        return StatusCode::NOT_FOUND.into_response();
    }
    let path = album.dir.path.join("album").join(name);
    let mut response = tower_http::services::ServeFile::new(path)
        .try_call(req)
        .await
        .unwrap()
        .into_response();
    response
        .headers_mut()
        .insert("cache-control", "private, no-store".parse().unwrap());
    response
}

#[cfg(test)]
#[tokio::test]
async fn rejects_unknown_and_expired_tickets() {
    TICKETS
        .lock()
        .await
        .insert("expired".into(), ("test".into(), Instant::now() - TTL));
    for token in ["unknown", "expired"] {
        let response = file(
            Param((token.into(), "0000.opus".into())),
            Request::default(),
        )
        .await;
        assert_eq!(response.status(), StatusCode::NOT_FOUND);
    }
}
