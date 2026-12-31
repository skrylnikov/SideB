//! Only a vector or an audio print crosses the network. Map public IDs back
//! to playable files locally, never by display name or an untrusted file ID.
use super::*;
use sqlx::{Connection, sqlite::SqliteConnectOptions};

pub(crate) fn enabled() -> bool {
    !community::initial_peers().is_empty()
}

async fn local_ids(s: &Server, mode: &str) -> anyhow::Result<BTreeMap<String, String>> {
    let path = s.data.join("community-originals.db");
    if mode == "off" || !path.try_exists()? {
        return Ok(BTreeMap::new());
    }
    let mut db = sqlx::SqliteConnection::connect_with(
        &SqliteConnectOptions::new().filename(path).read_only(true),
    )
    .await?;
    let publications: BTreeMap<String, String> =
        sqlx::query_as("SELECT term,id FROM originals WHERE removing=0")
            .fetch_all(&mut db)
            .await?
            .into_iter()
            .collect();
    let files=sqlx::query_as::<_,(String,String)>("SELECT p.token,f.id FROM mesh_publications p JOIN catalog_files f ON f.id=p.file_id WHERE ?='all' OR EXISTS(SELECT 1 FROM mesh_selected m WHERE m.file_id=f.id AND m.stamp=f.stamp)").bind(mode).fetch_all(&s.db).await?;
    Ok(files
        .into_iter()
        .filter_map(|(token, id)| Some((publications.get(&token)?.clone(), id)))
        .collect())
}

pub(crate) async fn query(
    s: &Server,
    id: &str,
    identify: bool,
    wave: bool,
) -> anyhow::Result<Response> {
    let (mode, receive, _, report) = community::settings(s).await?;
    if !receive {
        return Ok((StatusCode::FORBIDDEN, "Поиск в сообществе выключен").into_response());
    }
    let local = local_ids(s, &mode).await?;
    let policies = community::policies(s).await?;
    let author = serde_json::from_str::<Value>(&report)?["author"]
        .as_str()
        .unwrap_or_default()
        .to_owned();
    let mut snapshot = None;
    let probe = if wave && id.starts_with("mesh-") {
        #[cfg(unix)]
        {
            let Some((source, v)) = crate::albums::community::vector(id).await else {
                return Ok(StatusCode::NO_CONTENT.into_response());
            };
            if policies.get(&source).is_some_and(|p| p == "blocked") {
                return Ok(StatusCode::NO_CONTENT.into_response());
            }
            json!({"wave":v})
        }
        #[cfg(not(unix))]
        return Ok(StatusCode::NO_CONTENT.into_response());
    } else {
        let Some(t) = lookup_track(s, id).await? else {
            return Ok(StatusCode::CONFLICT.into_response());
        };
        if wave && !local.values().any(|v| v == id) {
            return Ok(StatusCode::NO_CONTENT.into_response());
        }
        snapshot = Some(t.snapshot.clone());
        if identify {
            let Some(fp) = fingerprint(s, &t).await? else {
                return Ok((
                    StatusCode::UNPROCESSABLE_ENTITY,
                    "Нет подходящего отпечатка Chromaprint",
                )
                    .into_response());
            };
            json!({"chromaprint":fp})
        } else {
            let Some(v) = vector(s, &t).await else {
                return Ok((
                    StatusCode::UNPROCESSABLE_ENTITY,
                    "Нет вектора CLAP. Запустите анализ музыки.",
                )
                    .into_response());
            };
            if wave {
                json!({"wave":v})
            } else {
                json!({"clap":v})
            }
        }
    };
    let mut cmd = command(&binary());
    cmd.arg("community-acoustic")
        .args(community::initial_peers())
        .env("SIFTMESH_CONTACTS", s.data.join("community-contacts.db"));
    let Ok(Ok(reply)) = timeout(
        Duration::from_secs(if wave { 4 } else { 12 }),
        community::guest(cmd, probe),
    )
    .await
    else {
        return Ok((
            StatusCode::SERVICE_UNAVAILABLE,
            "Поиск по звучанию недоступен",
        )
            .into_response());
    };
    let mut remote = Vec::<Value>::new();
    let rows = reply["hits"].as_array().context("missing hits")?;
    let local_id = |h: &Value| {
        if h["author"] == author {
            local.get(h["id"].as_str()?)
        } else {
            None
        }
    };
    let seed = rows
        .iter()
        .find(|h| local_id(h).is_some_and(|k| k == id))
        .map(|h| &h["appearance"]["recording"]);
    let mut hits = Vec::new();
    let mut order = Vec::new();
    let mut seen = HashSet::new();
    for h in rows {
        let source = h["author"].as_str().context("missing author")?;
        if policies.get(source).is_some_and(|v| v == "blocked") {
            continue;
        }
        #[cfg(unix)]
        if wave && source != author && h["appearance"]["torrent"].is_null() {
            crate::albums::community::register(h, id).await;
        }
        let recording = &h["appearance"]["recording"];
        if !identify
            && source == author
            && (seed == Some(recording) || local_id(h).is_some_and(|x| x == id))
        {
            continue;
        }
        let key = format!(
            "{}:{}",
            source,
            h["id"].as_str().context("missing publication")?
        );
        if identify {
            hits.push(json!({"source":source,"id":key,"fields":h["card"],"common":[],"warnings":["edition_unverified"],"distance":h["distance"],"shift":h["shift"]}));
        } else if (!wave || source == author || !h["appearance"]["torrent"].is_null())
            && seen.insert((source, recording.as_str()))
        {
            if let Some(k) = local_id(h) {
                order.push(k.clone())
            } else if wave && !author.is_empty() && source != author && remote.len() < 6 {
                #[cfg(unix)]
                if let Some(track) = crate::albums::community::register(h, id).await {
                    order.push(track["id"].as_str().unwrap().to_owned());
                    remote.push(track);
                }
            }
            hits.push(json!({"id":key,"sources":[source],"fields":h["card"],"cosine":h["cosine"]}));
        }
    }
    let mut result =
        json!({"partial":reply["partial"],"holders":reply["holders"],"snapshot":snapshot});
    if wave {
        crate::albums::availability::prefer(&mut remote, &mut order).await;
        return Ok(Json(json!({"remote":remote,"order":order,"partial":reply["partial"],"holders":reply["holders"]})).into_response());
    }
    if identify {
        // Prints describe the opening segment only. Editions require review.
        result["status"] = json!(if hits.is_empty() { "none" } else { "review" });
        result["candidates"] = json!(hits);
    } else {
        result["hits"] = json!(hits)
    }
    Ok(Json(result).into_response())
}
