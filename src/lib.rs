#[cfg(unix)]
mod albums;
mod artists;
mod audio_index;
mod catalog;
mod collection;
mod colors;
mod connect;
mod copies;
mod cue;
mod dedupe;
mod embeat;
mod enrich;
mod jobs;
mod listener;
mod mesh;
mod metadata;
mod operations;
mod providers;
mod quality;
mod sound;
use axum::{
    Json, Router,
    extract::{Path as AxPath, Query, Request, State},
    http::StatusCode,
    middleware::{self, Next},
    response::{IntoResponse, Response},
    routing::{get, post},
};
use serde_json::{Value, json};
use sqlx::SqlitePool;
use std::{env, path::PathBuf, sync::Arc};
use tokio::sync::Mutex;
type App = Arc<Server>;
struct Server {
    db: SqlitePool,
    data: PathBuf,
    music: Vec<PathBuf>,
    work: PathBuf,
    downloads: PathBuf,
    transfers: Mutex<std::collections::HashMap<String, jobs::Live>>,
    password: String,
    session: String,
    scan: Mutex<String>,
    recommendations: Mutex<listener::Catalog>,
    convert: Mutex<()>,
    providers: providers::Providers,
    mesh: mesh::Service,
}
#[derive(Debug)]
struct Error(anyhow::Error);
impl<E: Into<anyhow::Error>> From<E> for Error {
    fn from(e: E) -> Self {
        Self(e.into())
    }
}
impl IntoResponse for Error {
    fn into_response(self) -> Response {
        eprintln!("{:#}", self.0);
        (
            StatusCode::INTERNAL_SERVER_ERROR,
            "Ошибка операции. Проверьте журнал SideB",
        )
            .into_response()
    }
}
type Result<T> = std::result::Result<T, Error>;
async fn guard(State(s): State<App>, req: Request, next: Next) -> Response {
    if req.method() == "POST" && !req.headers().contains_key("x-sideb") {
        return StatusCode::FORBIDDEN.into_response();
    }
    if !req
        .headers()
        .get("cookie")
        .and_then(|v| v.to_str().ok())
        .is_some_and(|c| {
            c.split(';')
                .any(|v| v.trim().strip_prefix("sideb=") == Some(&s.session))
        })
    {
        return StatusCode::UNAUTHORIZED.into_response();
    }
    next.run(req).await
}
async fn login(State(s): State<App>, Json(p): Json<String>) -> Response {
    if p != s.password {
        tokio::time::sleep(std::time::Duration::from_secs(1)).await;
        return StatusCode::UNAUTHORIZED.into_response();
    }
    (
        [(
            "set-cookie",
            format!("sideb={}; HttpOnly; SameSite=Strict; Path=/", s.session),
        )],
        StatusCode::NO_CONTENT.into_response(),
    )
        .into_response()
}
async fn scan(State(s): State<App>) -> StatusCode {
    let mut status = s.scan.lock().await;
    if *status == "running" {
        return StatusCode::ACCEPTED;
    }
    *status = "running".into();
    drop(status);
    tokio::spawn(async move {
        let mut count = 0;
        let mut failures = Vec::new();
        for library in &s.music {
            match catalog::scan(&s.db, library).await {
                Ok(n) => count += n,
                Err(e) => failures.push(format!("{} — {e}", library.display())),
            }
        }
        let result = if failures.is_empty() {
            Ok(count)
        } else {
            Err(anyhow::anyhow!("{}", failures.join(", ")))
        };
        let imported = catalog::refresh_imports(&s.db, &s.downloads).await;
        operations::report(
            &s.db,
            "Сканирование",
            result.as_ref().err().map(|e| anyhow::anyhow!("{e}")),
        )
        .await;
        operations::report(
            &s.db,
            "Импорт",
            imported.as_ref().err().map(|e| anyhow::anyhow!("{e}")),
        )
        .await;
        // Folder artwork can change independently of the audio stamp.
        if result.is_ok() {
            let _ = sqlx::query("UPDATE catalog_state SET version=version+1")
                .execute(&s.db)
                .await;
        }
        *s.scan.lock().await = match result {
            Ok(n) => match imported {
                Ok(0) => format!("Найдено файлов: {n}"),
                Ok(count) => format!("Найдено файлов: {n}. Обновлено из загрузок: {count}"),
                Err(e) => {
                    eprintln!("{e}");
                    format!("Найдено файлов: {n}. Ошибка обновления загрузок")
                }
            },
            Err(e) => {
                eprintln!("{e}");
                "Папка недоступна".into()
            }
        };
    });
    StatusCode::ACCEPTED
}
fn directory(key: &str, default: &str) -> PathBuf {
    env::var_os(key)
        .map(PathBuf::from)
        .unwrap_or_else(|| default.into())
}
#[tokio::main]
pub async fn run(desktop: bool) -> anyhow::Result<()> {
    if desktop {
        // The parent owns the write end even if the UI crashes.
        std::thread::spawn(|| {
            let _ = std::io::stdin().read_line(&mut String::new());
            std::process::exit(0);
        });
    }
    let data = directory("SIDEB_DATA", "data");
    let music: Vec<PathBuf> = match env::var("SIDEB_LIBRARIES") {
        Ok(raw) => serde_json::from_str(&raw)?,
        Err(_) => vec![directory("SIDEB_MUSIC", "music")],
    };
    let (work, downloads) = match env::var_os("SIDEB_WORK") {
        Some(dir) => {
            let root = PathBuf::from(dir).canonicalize()?;
            (root.clone(), root.join("downloads"))
        }
        None => (
            data.join("albums"),
            directory("SIDEB_DOWNLOADS", "downloads"),
        ),
    };
    let music = music
        .into_iter()
        .map(|p| p.canonicalize().unwrap_or(p))
        .collect::<Vec<_>>();
    for library in &music {
        anyhow::ensure!(
            !library.as_os_str().is_empty()
                && !library.starts_with(&work)
                && !work.starts_with(library),
            "external library overlaps SideB working directory"
        );
    }
    for p in [&data.join("cache"), &downloads] {
        std::fs::create_dir_all(p)?
    }
    #[cfg(unix)]
    if env::args().nth(1).as_deref() == Some("--checkpoint-seeds") {
        let db = SqlitePool::connect_with(
            sqlx::sqlite::SqliteConnectOptions::new().filename(data.join("sideb.db")),
        )
        .await?;
        return albums::resume::warm(&db, &work.canonicalize()?).await;
    }
    let _lock = if desktop {
        let lock = std::fs::File::create(data.join("owner.lock"))?;
        lock.try_lock()?;
        Some(lock)
    } else {
        None
    };
    let password = if desktop {
        uuid::Uuid::new_v4().to_string()
    } else {
        env::var("SIDEB_PASSWORD").unwrap_or_default()
    };
    anyhow::ensure!(password.len() >= 12, "Set SIDEB_PASSWORD (12+ bytes)");
    let db = SqlitePool::connect_with(
        sqlx::sqlite::SqliteConnectOptions::new()
            .filename(data.join("sideb.db"))
            .create_if_missing(true),
    )
    .await?;
    catalog::init(&db).await?;
    catalog::retain_sources(&db, &music, &downloads).await?;
    jobs::Utp::init(&db).await?;
    let stored_cookie: Option<String> =
        sqlx::query_scalar("SELECT rutracker_cookie FROM tracker_settings WHERE id=1")
            .fetch_optional(&db)
            .await?;
    let providers = match stored_cookie.filter(|value| !value.trim().is_empty()) {
        Some(cookie) => providers::Providers::with_cookie(cookie)?,
        None => providers::Providers::new()?,
    };
    let s = Arc::new(Server {
        db,
        data,
        work,
        downloads,
        music,
        password,
        session: uuid::Uuid::new_v4().to_string(),
        transfers: Default::default(),
        scan: Mutex::default(),
        recommendations: Mutex::default(),
        convert: Mutex::default(),
        providers,
        mesh: mesh::Service::default(),
    });
    let (restored, ready) = tokio::sync::oneshot::channel();
    #[cfg(unix)]
    albums::start(&s, restored).await?;
    #[cfg(not(unix))]
    drop(restored);
    #[cfg(unix)]
    tokio::spawn(albums::saved::worker(s.clone()));
    scan(State(s.clone())).await;
    tokio::spawn(operations::scheduler(s.clone()));
    tokio::spawn(copies::worker(s.clone()));
    tokio::spawn(colors::worker(s.clone()));
    tokio::spawn(sound::worker(s.db.clone()));
    tokio::spawn(audio_index::worker(s.clone()));
    tokio::spawn(embeat::worker(s.clone()));
    tokio::spawn(enrich::worker(s.clone()));
    #[cfg(unix)]
    tokio::spawn(albums::profiles::worker(s.clone()));
    tokio::spawn(jobs::worker(s.clone()));
    let volunteer = mesh::volunteer::init(s.clone()).await?;
    mesh::community::start(s.clone(), ready);
    let mut api = Router::new();
    if desktop {
        api = api.route("/desktop/tracks", get(catalog::desktop)).route(
            "/desktop/scan",
            get(|State(s): State<App>| async move { Json(s.scan.lock().await.clone()) }),
        );
    }
    #[cfg(unix)]
    let api = api
        .route(
            "/siftmesh/saved",
            get(albums::saved::list).post(albums::saved::enqueue),
        )
        .route(
            "/artist-photos",
            post(albums::portraits::change).layer(axum::extract::DefaultBodyLimit::max(10 << 20)),
        )
        .route(
            "/artist-photos/{hash}/{file}",
            get(albums::portraits::image),
        )
        .route("/copies/compact", post(copies::compact::compact))
        .route("/artist-card", get(albums::profiles::card))
        .route("/artist-profiles/{id}/{file}", get(albums::profiles::image))
        .route("/jobs/uploads", get(albums::uploads))
        .route("/siftmesh/albums", get(albums::shares).post(albums::share))
        .route("/siftmesh/albums/settings", post(albums::configure))
        .route("/siftmesh/albums/publish-all", post(albums::publish_all))
        .route("/siftmesh/seed/{hash}", get(albums::webseed::manifest))
        .route("/siftmesh/wave/{id}", get(albums::wave))
        .route("/siftmesh/audio/{id}/{version}/{kind}", get(albums::media));
    let api = api
        .route_service(
            "/lab",
            tower_http::services::ServeFile::new(s.data.join("lab.json")),
        )
        .route("/quality/lab", get(quality::lab))
        .route("/quality/clip/{id}/{kind}", get(quality::clip))
        .route(
            "/connect",
            get(connect::read)
                .post(connect::write)
                .layer(axum::Extension(connect::Slot::default())),
        )
        .route("/recommendations", post(listener::recommend))
        .route("/listener", get(listener::read).post(listener::write))
        .route("/history", get(collection::history))
        .route("/playlists", get(collection::lists).post(collection::save))
        .route("/tracks", get(catalog::list))
        .route("/copies", get(copies::list).post(copies::choose))
        .route(
            "/tracks/{id}",
            post(metadata::revise).get(metadata::history),
        )
        .route("/tracks/{id}/{kind}", get(catalog::media))
        .route("/siftmesh", get(mesh::status).post(mesh::scan))
        .route("/siftmesh/recordings/match", post(mesh::recordings::decide))
        .route("/siftmesh/recordings", post(mesh::recordings::search))
        .route(
            "/siftmesh/community",
            get(mesh::community::status).post(mesh::community::configure),
        )
        .route("/catalog/artist", post(embeat::artist))
        .route("/siftmesh/community/track", post(mesh::community::track))
        .route("/siftmesh/community/search", post(mesh::community::search))
        .route("/siftmesh/community/trust", post(mesh::community::trust))
        .route(
            "/siftmesh/volunteer",
            get(mesh::volunteer::read)
                .post(mesh::volunteer::write)
                .layer(axum::Extension(volunteer)),
        )
        .route("/siftmesh/query", post(mesh::query))
        .route("/siftmesh/topology", get(mesh::topology))
        .route("/siftmesh/apply", post(mesh::apply))
        .route(
            "/siftmesh/recordings/participants",
            post(artists::participants::save),
        )
        .route("/artist-rule", post(artists::save))
        .route("/metadata", post(catalog::batch))
        .route("/enrichment/undo", post(enrich::undo))
        .route("/enrichment", get(enrich::status).post(enrich::configure))
        .route("/operations", get(operations::status))
        .route("/operations/{task}", post(operations::reset))
        .route("/scan", post(scan))
        .route("/settings/utp", get(jobs::settings).post(jobs::configure))
        .route(
            "/settings/rutracker",
            get(providers::rutracker_settings).post(providers::configure_rutracker),
        )
        .route("/search/{provider}/topic", get(providers::tracker_topic))
        .route("/search/{provider}", get(providers::search))
        .route("/jobs", get(jobs::list).post(jobs::add))
        .route("/jobs/{id}/{action}", post(jobs::action))
        .route_layer(middleware::from_fn_with_state(s.clone(), guard))
        .route("/login", post(login));
    #[cfg(unix)]
    let api = api.route("/seed/{ticket}/album/{file}", get(albums::webseed::file));
    let session = s.session.clone();
    let mut app = Router::new().nest("/api", api).with_state(s);
    if !desktop {
        app = app.fallback_service(tower_http::services::ServeDir::new("web/dist"));
    }
    let address = if desktop {
        "127.0.0.1:0".into()
    } else {
        env::var("SIDEB_BIND").unwrap_or_else(|_| "127.0.0.1:3080".into())
    };
    let listener = tokio::net::TcpListener::bind(address).await?;
    if desktop {
        println!(
            "{}",
            json!([format!("http://{}", listener.local_addr()?), session])
        );
    } else {
        println!("SideB http://{}", listener.local_addr()?);
    }
    axum::serve(listener, app).await?;
    Ok(())
}
