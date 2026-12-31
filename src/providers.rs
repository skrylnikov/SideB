use super::*;
use sideb_catalogs::{Catalog, Source};
use sideb_sdk::{MetadataProvider, TrackerProvider};
use std::{collections::HashMap, time::Duration};
#[derive(Default)]
pub struct Providers {
    pub artwork: Option<Box<dyn sideb_sdk::ArtworkProvider>>,
    metadata: HashMap<&'static str, Box<dyn MetadataProvider>>,
    trackers: HashMap<&'static str, Box<dyn TrackerProvider>>,
    rutracker_cookie: std::sync::Arc<std::sync::Mutex<String>>,
    rutracker_credentials: bool,
}
impl Providers {
    pub fn sources(&self) -> Vec<&'static str> {
        ["musicbrainz", "deezer", "itunes", "lastfm"]
            .into_iter()
            .filter(|name| self.metadata.contains_key(name))
            .collect()
    }
    pub fn rutracker_configured(&self) -> bool {
        self.rutracker_credentials
            || match self.rutracker_cookie.lock() {
                Ok(value) => !value.trim().is_empty(),
                Err(e) => !e.into_inner().trim().is_empty(),
            }
    }
    pub fn set_rutracker_cookie(&self, value: &str) {
        let mut cookie = self
            .rutracker_cookie
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        *cookie = value.to_owned();
    }

    pub fn new() -> anyhow::Result<Self> {
        Self::with_cookie(env::var("RUTRACKER_COOKIE").unwrap_or_default())
    }
    pub fn client() -> reqwest::Result<reqwest::Client> {
        reqwest::Client::builder()
            .user_agent(format!(
                "SideB/0.1.0 ({})",
                env::var("SIDEB_CONTACT").unwrap_or_else(|_| "self-hosted".into())
            ))
            .timeout(Duration::from_secs(18))
            .redirect(reqwest::redirect::Policy::none())
            .build()
    }

    pub fn with_cookie(cookie: String) -> anyhow::Result<Self> {
        let client = Self::client()?;

        let mut registry = Self {
            artwork: Some(Box::new(sideb_musicbrainz::CoverArchive(client.clone()))),
            ..Self::default()
        };
        registry.metadata.insert(
            "musicbrainz",
            Box::new(sideb_musicbrainz::MusicBrainz::new(client.clone())),
        );
        registry.metadata.insert(
            "itunes",
            Box::new(Catalog::new(client.clone(), Source::Itunes)),
        );
        registry.metadata.insert(
            "deezer",
            Box::new(Catalog::new(client.clone(), Source::Deezer)),
        );
        if let Ok(key) = env::var("LASTFM_API_KEY")
            && !key.trim().is_empty()
        {
            registry.metadata.insert(
                "lastfm",
                Box::new(Catalog::new(
                    client.clone(),
                    Source::Lastfm(key.trim().to_owned()),
                )),
            );
        }
        let credentials = match (
            env::var("RUTRACKER_USERNAME"),
            env::var("RUTRACKER_PASSWORD"),
        ) {
            (Ok(username), Ok(password)) if !username.trim().is_empty() && !password.is_empty() => {
                Some((username, password))
            }
            _ => None,
        };
        let has_credentials = credentials.is_some();
        let cookie = std::sync::Arc::new(std::sync::Mutex::new(cookie));
        registry.rutracker_cookie = cookie.clone();
        registry.rutracker_credentials = has_credentials;
        registry.trackers.insert(
            "rutracker",
            Box::new(sideb_rutracker::RuTracker {
                client,
                cookie,
                credentials,
                session: tokio::sync::Mutex::new(None),
                clearance: tokio::sync::Mutex::new(None),
                byparr_url: env::var("BYPARR_URL").ok().filter(|v| !v.trim().is_empty()),
                flaresolverr_url: env::var("FLARESOLVERR_URL")
                    .ok()
                    .filter(|v| !v.trim().is_empty()),
            }),
        );
        Ok(registry)
    }
}
#[derive(serde::Deserialize)]
pub struct Search {
    q: String,
    source: Option<String>,
}
pub async fn search(
    State(s): State<App>,
    AxPath(provider): AxPath<String>,
    Query(search): Query<Search>,
) -> Result<Response> {
    let q = search.q.trim();
    if q.is_empty() || q.len() > 400 {
        return Ok(StatusCode::BAD_REQUEST.into_response());
    }

    let lookup = provider == "release";
    let editions = lookup || provider == "releases";
    let source = search.source.as_deref().unwrap_or("musicbrainz");
    if editions && !s.providers.metadata.contains_key(source) {
        return Ok(StatusCode::NOT_FOUND.into_response());
    }
    if lookup && source == "musicbrainz" && uuid::Uuid::try_parse(q).is_err() {
        return Ok(StatusCode::BAD_REQUEST.into_response());
    }
    if editions || provider == "musicbrainz" {
        return Ok(
            match metadata(
                &s,
                if editions { source } else { "musicbrainz" },
                &provider,
                q,
            )
            .await
            {
                Ok(data) => Json(data).into_response(),
                Err(_) => (
                    StatusCode::SERVICE_UNAVAILABLE,
                    "Источник метаданных временно недоступен. Повторите поиск позже.",
                )
                    .into_response(),
            },
        );
    }
    if provider == "rutracker" && !s.providers.rutracker_configured() {
        return Ok((
            StatusCode::SERVICE_UNAVAILABLE,
            "Укажите Cookie RuTracker в настройках",
        )
            .into_response());
    }
    if let Some(plugin) = s.providers.trackers.get(provider.as_str()) {
        return Ok(match plugin.torrents(q).await {
            Ok(topics) => {
                let library = dedupe::Library::load(&s.db).await?;
                let items = topics
                    .into_iter()
                    .map(|topic| {
                        let matched = library.match_topic(&topic);
                        let mut value = serde_json::to_value(&topic).unwrap_or(Value::Null);
                        value["library"] = serde_json::to_value(matched).unwrap_or(Value::Null);
                        value
                    })
                    .collect::<Vec<_>>();
                Json(items).into_response()
            }
            Err(_) => (
                StatusCode::BAD_GATEWAY,
                "Трекер недоступен. Проверьте сессию на сервере.",
            )
                .into_response(),
        });
    }
    if provider == "rutracker" {
        return Ok((
            StatusCode::SERVICE_UNAVAILABLE,
            "Укажите Cookie RuTracker в настройках",
        )
            .into_response());
    }
    Ok(StatusCode::NOT_FOUND.into_response())
}
#[derive(serde::Deserialize)]
pub struct TopicQuery {
    t: u64,
}
pub async fn tracker_topic(
    State(s): State<App>,
    AxPath(provider): AxPath<String>,
    Query(q): Query<TopicQuery>,
) -> Result<Response> {
    if provider == "rutracker" && !s.providers.rutracker_configured() {
        return Ok((
            StatusCode::SERVICE_UNAVAILABLE,
            "Укажите Cookie RuTracker в настройках",
        )
            .into_response());
    }
    let Some(plugin) = s.providers.trackers.get(provider.as_str()) else {
        if provider == "rutracker" {
            return Ok((
                StatusCode::SERVICE_UNAVAILABLE,
                "Укажите Cookie RuTracker в настройках",
            )
                .into_response());
        }
        return Ok(StatusCode::NOT_FOUND.into_response());
    };
    let key = format!("{provider}:topic:v2");
    let query = q.t.to_string();
    let cached = sqlx::query_scalar::<_, String>(
        "SELECT response FROM provider_cache WHERE provider=? AND query=? AND created>unixepoch()-86400",
    )
    .bind(&key)
    .bind(&query)
    .fetch_optional(&s.db)
    .await?;
    let topic: sideb_sdk::TopicDetails = if let Some(cached) = cached {
        serde_json::from_str(&cached)?
    } else {
        let Ok(Ok(topic)) = tokio::time::timeout(Duration::from_secs(25), plugin.topic(q.t)).await
        else {
            return Ok((
                StatusCode::BAD_GATEWAY,
                "Не удалось загрузить подробности темы. Повторите позже.",
            )
                .into_response());
        };
        let body = serde_json::to_string(&topic)?;
        sqlx::query("INSERT OR REPLACE INTO provider_cache(provider,query,response) VALUES(?,?,?)")
            .bind(&key)
            .bind(&query)
            .bind(&body)
            .execute(&s.db)
            .await?;
        topic
    };
    let library = dedupe::Library::load(&s.db).await?;
    let matched = library.match_details(&topic);
    let mut value = serde_json::to_value(&topic)?;
    value["library"] = serde_json::to_value(matched)?;
    Ok(Json(value).into_response())
}

pub async fn metadata(s: &App, source: &str, provider: &str, q: &str) -> anyhow::Result<Value> {
    let lookup = provider == "release";
    anyhow::ensure!(
        source != "musicbrainz" || !lookup || uuid::Uuid::try_parse(q).is_ok(),
        "Invalid release"
    );
    let key = if source == "musicbrainz" {
        provider.to_owned()
    } else {
        format!("{source}:{provider}")
    };
    let cached=sqlx::query_scalar::<_,String>("SELECT response FROM provider_cache WHERE provider=? AND query=? AND created>unixepoch()-86400")
      .bind(&key).bind(q).fetch_optional(&s.db).await?;
    if let Some(cached) = cached {
        return Ok(serde_json::from_str(&cached)?);
    }
    if lookup
        && (source == "musicbrainz" && !q.contains(':')
            || matches!(source, "deezer" | "itunes" | "lastfm")
                && q.split_once(':')
                    .is_some_and(|(prefix, _)| prefix == source))
        && let Some(edition) = mesh::community::edition(s, json!({"release":q})).await
        && edition.release == q
    {
        return Ok(json!([edition]));
    }
    let plugin = s
        .providers
        .metadata
        .get(source)
        .ok_or_else(|| anyhow::anyhow!("Provider not configured"))?;
    let result = tokio::time::timeout(Duration::from_secs(25), async {
        if provider == "musicbrainz" {
            plugin.recordings(q).await.map(|r| json!(r))
        } else {
            plugin.editions(q, lookup).await.map(|r| json!(r))
        }
    })
    .await??;
    sqlx::query("DELETE FROM provider_cache WHERE created<=unixepoch()-86400")
        .execute(&s.db)
        .await?;
    sqlx::query("INSERT OR REPLACE INTO provider_cache(provider,query,response) VALUES(?,?,?)")
        .bind(key)
        .bind(q)
        .bind(result.to_string())
        .execute(&s.db)
        .await?;
    Ok(result)
}

pub async fn rutracker_settings(State(s): State<App>) -> Result<Json<Value>> {
    let stored: Option<String> =
        sqlx::query_scalar("SELECT rutracker_cookie FROM tracker_settings WHERE id=1")
            .fetch_optional(&s.db)
            .await?;
    Ok(Json(json!({
        "configured": s.providers.rutracker_configured(),
        "stored": stored.is_some_and(|value| !value.trim().is_empty()),
    })))
}
#[derive(serde::Deserialize)]
pub struct RuTrackerSettings {
    cookie: String,
}
pub async fn configure_rutracker(
    State(s): State<App>,
    Json(data): Json<RuTrackerSettings>,
) -> Result<Response> {
    let cookie = data.cookie.trim();
    if cookie.is_empty() || cookie.len() > 8192 || cookie.chars().any(char::is_control) {
        return Ok((
            StatusCode::BAD_REQUEST,
            "Вставьте Cookie RuTracker одной строкой",
        )
            .into_response());
    }
    sqlx::query(
        "INSERT INTO tracker_settings(id,rutracker_cookie) VALUES(1,?)
         ON CONFLICT(id) DO UPDATE SET rutracker_cookie=excluded.rutracker_cookie",
    )
    .bind(cookie)
    .execute(&s.db)
    .await?;
    s.providers.set_rutracker_cookie(cookie);
    Ok(StatusCode::NO_CONTENT.into_response())
}
