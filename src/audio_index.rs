use super::*;
use std::time::{Duration, UNIX_EPOCH};
use tokio::process::Command;

fn enabled() -> bool {
    env::var("SIDEB_AUTO_INDEX").as_deref() != Ok("0")
}

pub async fn status(s: &App) -> Value {
    let mut info = tokio::fs::read(s.data.join("lab-status.json"))
        .await
        .ok()
        .and_then(|b| serde_json::from_slice::<Value>(&b).ok())
        .filter(Value::is_object)
        .unwrap_or_else(|| json!({}));
    if !enabled() {
        info["stage"] = json!("off");
    }
    if let Some(stamp) = tokio::fs::metadata(s.data.join("lab.json"))
        .await
        .ok()
        .and_then(|m| m.modified().ok())
        .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
    {
        info["revision"] = json!(stamp.as_nanos().to_string());
    }
    info
}

async fn build(s: &App) -> anyhow::Result<bool> {
    let local = PathBuf::from(".venv-index/bin/python");
    let python = env::var_os("SIDEB_INDEX_PYTHON").unwrap_or_else(|| {
        if local.is_file() {
            local.into_os_string()
        } else {
            "python3".into()
        }
    });
    let mut command = Command::new(python);
    command
        .kill_on_drop(true)
        .arg("research/build_lab.py")
        .arg("--auto")
        .arg("--data")
        .arg(&s.data)
        .env("OPENBLAS_NUM_THREADS", "1")
        .env("OMP_NUM_THREADS", "1")
        .env("HF_HUB_OFFLINE", "1")
        .env_remove("SIDEB_PASSWORD")
        .env_remove("RUTRACKER_COOKIE")
        .env_remove("RUTRACKER_PASSWORD");
    if let Some(dir) = env::var_os("SIDEB_CLAP_DIR") {
        command.arg("--clap").arg(dir);
    }
    let result = command.status().await?;
    if result.code() == Some(3) {
        return Ok(false);
    }
    anyhow::ensure!(
        result.success(),
        "Ошибка индекса. Проверьте Python, NumPy и окружение CLAP в журнале SideB"
    );
    Ok(true)
}

pub async fn worker(s: App) {
    if !enabled() {
        return;
    }
    let mut previous = None;
    let mut retry = tokio::time::Instant::now();
    loop {
        tokio::time::sleep(Duration::from_secs(10)).await;
        if *s.scan.lock().await == "running" {
            continue;
        }
        let signature = sqlx::query_scalar::<_, String>(
            "SELECT coalesce(group_concat(id||':'||stamp ORDER BY id),'')
             FROM files WHERE available=1 AND json_extract(tags,'$.duration')>=36",
        )
        .fetch_one(&s.db)
        .await;
        let key = match signature {
            Ok(key) => key,
            Err(e) => {
                operations::report(&s.db, "Индекс звучания", Some(e.into())).await;
                continue;
            }
        };
        if previous.as_ref() == Some(&key) && retry > tokio::time::Instant::now() {
            continue;
        }
        previous = Some(key);
        match build(&s).await {
            Ok(complete) => {
                retry = tokio::time::Instant::now()
                    + Duration::from_secs(if complete { 86400 } else { 300 });
                operations::report(&s.db, "Индекс звучания", None).await;
            }
            Err(e) => {
                retry = tokio::time::Instant::now() + Duration::from_secs(300);
                let tmp = s.data.join("lab-status.tmp");
                if tokio::fs::write(&tmp, br#"{"stage":"error"}"#)
                    .await
                    .is_ok()
                {
                    let _ = tokio::fs::rename(tmp, s.data.join("lab-status.json")).await;
                }
                operations::report(&s.db, "Индекс звучания", Some(e)).await;
            }
        }
    }
}
