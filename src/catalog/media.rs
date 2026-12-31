use super::*;
use tokio::process::Command;

pub async fn media(
    State(s): State<App>,
    AxPath((id, kind)): AxPath<(String, String)>,
    req: Request,
) -> Result<Response> {
    #[cfg(unix)]
    let size = if kind == "cover" {
        #[derive(serde::Deserialize)]
        struct Cover {
            size: Option<u16>,
        }
        match Query::<Cover>::try_from_uri(req.uri()) {
            Ok(Query(Cover { size: None })) => 0,
            Ok(Query(Cover {
                size: Some(n @ (128 | 640 | 1000)),
            })) => n,
            _ => return Ok(StatusCode::BAD_REQUEST.into_response()),
        }
    } else {
        0
    };
    #[cfg(unix)]
    if kind == "cover" && id.starts_with("mesh-") {
        return Ok(albums::community::cover(&s.db, &id, size, req.headers()).await?);
    }
    let id = copies::playable(&s.db, id).await?;
    let Some((path, stamp, opus_rate, seconds)) = sqlx::query_as::<_, (String, String,Option<i64>,f64)>(
        "SELECT path,stamp,CASE WHEN tags->>'format'='opus' THEN CAST(coalesce(tags->>'$.lineage[#-1].rate',round((tags->>'bitrate')/1000.0)) AS INTEGER) END,CAST(coalesce(tags->>'duration',0) AS REAL) FROM files WHERE id=? AND available=1",
    )
    .bind(&id)
    .fetch_optional(&s.db)
    .await?
    else {
        return Ok(StatusCode::NOT_FOUND.into_response());
    };
    let archived = if kind == "original" {
        sqlx::query_as::<_, (String, String)>(
            "SELECT path,stamp FROM track_originals WHERE file_id=?",
        )
        .bind(&id)
        .fetch_optional(&s.db)
        .await?
    } else {
        None
    };
    let (path, stamp) = archived.unwrap_or((path, stamp));
    let original = Path::new(&path);
    if cue::source(original).canonicalize()? != cue::source(original) {
        return Ok(StatusCode::FORBIDDEN.into_response());
    }
    if kind == "waveform" {
        return Ok(
            Json(crate::sound::waveform(&s.db, &id, &stamp, original).await?).into_response(),
        );
    }
    if kind == "gain" {
        return Ok(Json(crate::sound::gain(&s.db, &id, &stamp, original).await?).into_response());
    }
    if kind == "cover" {
        let (embedded,release)=sqlx::query_as::<_,(bool,Option<String>)>("SELECT json_extract(tags,'$.cover'),json_extract(metadata,'$.release') FROM catalog_files WHERE id=?")
            .bind(&id).fetch_one(&s.db).await?;
        #[cfg(unix)]
        if size != 0 {
            use colors::Art;
            let (art, key) = if embedded {
                (
                    Art::Embedded(original.to_owned()),
                    format!("embedded:{id}:{stamp}"),
                )
            } else if let Some(file) = folder_art(original) {
                let key = format!(
                    "folder:{}:{}",
                    file.display(),
                    file_stamp(&file.metadata()?)?
                );
                (Art::Folder(file), key)
            } else if let Some(release) = release {
                let Some(version) = sqlx::query_scalar::<_, i64>(
                    "SELECT retry_after FROM release_art WHERE release=? AND jpeg IS NOT NULL",
                )
                .bind(&release)
                .fetch_optional(&s.db)
                .await?
                else {
                    return Ok(StatusCode::NOT_FOUND.into_response());
                };
                let key = format!("release:{release}:{version}");
                (Art::Remote(release), key)
            } else {
                return Ok(StatusCode::NOT_FOUND.into_response());
            };
            return Ok(albums::artwork::local(&s, art, &key, size, req.headers()).await?);
        }
        if !embedded {
            if let Some(art) = folder_art(original) {
                return Ok(tower_http::services::ServeFile::new(art)
                    .try_call(req)
                    .await
                    .unwrap()
                    .into_response());
            }
            let image = sqlx::query_scalar::<_, Vec<u8>>(
                "SELECT jpeg FROM release_art WHERE release=? AND jpeg IS NOT NULL",
            )
            .bind(release)
            .fetch_optional(&s.db)
            .await?;
            return Ok(match image {
                Some(bytes) => (
                    [
                        ("content-type", "image/jpeg"),
                        ("x-content-type-options", "nosniff"),
                    ],
                    bytes,
                )
                    .into_response(),
                None => StatusCode::NOT_FOUND.into_response(),
            });
        }
    }
    if let Some(profile) = kind.strip_suffix(".m4a") {
        let rate = match crate::quality::rate(profile) {
            Some(k) if !opus_rate.is_some_and(|n| n > 0 && n <= i64::from(k)) => Some(k),
            Some(_) => None,
            None if profile == "opus"
                && original
                    .extension()
                    .is_some_and(|e| e.eq_ignore_ascii_case("opus")) =>
            {
                None
            }
            None => return Ok(StatusCode::NOT_FOUND.into_response()),
        };
        return Ok(
            crate::quality::apple_opus(&s, &id, &stamp, original, rate, seconds, req).await?,
        );
    }
    let kind = match (opus_rate, crate::quality::rate(&kind)) {
        (Some(existing), Some(requested)) if existing > 0 && existing <= i64::from(requested) => {
            "audio"
        }
        _ => &kind,
    };
    serve_audio(&s, &id, &stamp, kind, original, req).await
}

pub(crate) async fn serve_audio(
    s: &App,
    id: &str,
    stamp: &str,
    kind: &str,
    original: &Path,
    req: Request,
) -> Result<Response> {
    let mut file = original.to_owned();
    if let Some(rate) = crate::quality::rate(kind) {
        return Ok(crate::quality::serve_ogg(s, id, stamp, original, rate, req).await?);
    } else if matches!(kind, "original" | "audio") && cue::source(original) != original {
        file = s.data.join(format!("cache/{id}-{stamp}.flac"));
        let _guard = s.convert.lock().await;
        if !file.exists() {
            quality::lossless(original, &file).await?;
            trim_cache(&file)?;
        }
    } else if matches!(kind, "cover" | "mp3" | "gapless") {
        let ext = match kind {
            "cover" => "jpg",
            "gapless" => "gapless.wav",
            _ => "mp3",
        };
        file = s.data.join(format!("cache/{id}-{stamp}.{ext}"));
        if !file.exists() {
            let _guard = s.convert.lock().await;
            if !file.exists() {
                let tmp = file.with_extension(format!("tmp.{ext}"));
                let args = if kind == "cover" {
                    &["-an", "-frames:v", "1", "-vf", "scale=480:-1"][..]
                } else if kind == "gapless" {
                    // FFmpeg honours the MP3 encoder delay and padding before Web Audio.
                    // The client falls back to streaming for buffers longer than 360s.
                    &[
                        "-map",
                        "0:a:0",
                        "-map_metadata",
                        "-1",
                        "-t",
                        "361",
                        "-c:a",
                        "pcm_s16le",
                    ][..]
                } else {
                    &["-vn", "-b:a", "256k"][..]
                };
                let mut cmd = Command::new("ffmpeg");
                cmd.kill_on_drop(true).args([
                    "-nostdin",
                    "-y",
                    "-v",
                    "error",
                    "-format_whitelist",
                    "mp3,flac,ogg,mov,mp4,m4a,3gp,3g2,mj2,ape,wv,wav",
                    "-protocol_whitelist",
                    "file",
                ]);
                let ok = cue::input(
                    &mut cmd,
                    if kind == "cover" {
                        cue::source(original)
                    } else {
                        original
                    },
                    0.,
                )
                .args(args)
                .arg(&tmp)
                .status()
                .await?;
                if !ok.success() {
                    return Ok(StatusCode::UNPROCESSABLE_ENTITY.into_response());
                }
                tokio::fs::rename(tmp, &file).await?;
                let keep = file.clone();
                tokio::task::spawn_blocking(move || trim_cache(&keep)).await??;
            }
        }
    } else if !matches!(kind, "audio" | "original") {
        return Ok(StatusCode::NOT_FOUND.into_response());
    }
    Ok(tower_http::services::ServeFile::new(file)
        .try_call(req)
        .await
        .unwrap()
        .into_response())
}

pub(crate) fn trim_cache(keep: &Path) -> std::io::Result<()> {
    trim_to(keep, 2 * 1024 * 1024 * 1024)
}

pub(crate) fn trim_to(keep: &Path, limit: u64) -> std::io::Result<()> {
    static TRIM: std::sync::Mutex<()> = std::sync::Mutex::new(());
    let _guard = TRIM.lock().unwrap_or_else(|e| e.into_inner());
    let mut items = Vec::new();
    let mut total = 0;
    for entry in std::fs::read_dir(keep.parent().unwrap())? {
        let entry = entry?;
        let path = entry.path();
        if !matches!(
            path.extension().and_then(|s| s.to_str()),
            Some("jpg" | "jxl" | "mp3" | "m4a" | "flac" | "opus" | "wav")
        ) {
            continue;
        }
        let info = entry.metadata()?;
        total += info.len();
        if path != keep {
            items.push((info.modified()?, info.len(), path))
        }
    }
    items.sort_unstable();
    for (_, size, path) in items {
        if total <= limit {
            break;
        }
        std::fs::remove_file(path)?;
        total -= size;
    }
    Ok(())
}
