use super::*;
use std::{path::Path, process::Stdio, time::Duration};
use tokio::{
    io::AsyncWriteExt,
    process::Command,
    time::{sleep, timeout},
};

fn hue(rgb: &[u8]) -> Option<i64> {
    let mut bins = [0u32; 24];
    for pixel in rgb.chunks_exact(3) {
        let [r, g, b] = [pixel[0], pixel[1], pixel[2]].map(f64::from);
        let max = r.max(g).max(b);
        let d = max - r.min(g).min(b);
        if d < 30. {
            continue;
        }
        let h = if max == r {
            (g - b) / d
        } else if max == g {
            2. + (b - r) / d
        } else {
            4. + (r - g) / d
        };
        bins[((6. + h) * 4.).round() as usize % 24] += d as u32;
    }
    let peak = *bins.iter().max()?;
    (peak > 0).then(|| bins.iter().position(|v| *v == peak).unwrap() as i64 * 15)
}

#[derive(Clone)]
pub(crate) enum Art {
    Embedded(PathBuf),
    Folder(PathBuf),
    Remote(String),
    Missing,
}
pub(crate) async fn frame(
    db: &SqlitePool,
    art: Art,
    filter: &str,
    format: &str,
) -> anyhow::Result<Vec<u8>> {
    let mut cmd = Command::new("ffmpeg");
    cmd.kill_on_drop(true)
        .args(["-nostdin", "-v", "error", "-threads", "1"]);
    let mut bytes = None;
    match art {
        Art::Missing => return Ok(Vec::new()),
        Art::Remote(key) => {
            bytes = Some(
                sqlx::query_scalar::<_, Vec<u8>>("SELECT jpeg FROM release_art WHERE release=?")
                    .bind(key)
                    .fetch_one(db)
                    .await?,
            );
            cmd.stdin(Stdio::piped()).args([
                "-protocol_whitelist",
                "pipe",
                "-f",
                "image2pipe",
                "-i",
                "pipe:0",
            ]);
        }
        Art::Embedded(path) | Art::Folder(path) => {
            let path = crate::cue::source(&path);
            anyhow::ensure!(path.canonicalize()? == path, "Путь к файлу изменился");
            cmd.args([
                "-protocol_whitelist",
                "file",
                "-format_whitelist",
                "mp3,flac,ogg,mov,mp4,m4a,3gp,3g2,mj2,ape,wv,wav,image2,jpeg_pipe,png_pipe",
                "-i",
            ])
            .arg(path);
        }
    }
    let ppm = format == "ppm";
    if ppm {
        cmd.args(["-c:v", "ppm"]);
    }
    let mut child = cmd
        .args([
            "-an",
            "-frames:v",
            "1",
            "-vf",
            filter,
            "-pix_fmt",
            if ppm { "rgb24" } else { format },
            "-threads",
            "1",
            "-f",
            if ppm { "image2pipe" } else { "rawvideo" },
            "pipe:1",
        ])
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()?;
    let stdin = child.stdin.take();
    let (_, out) = tokio::try_join!(
        async move {
            if let (Some(mut input), Some(data)) = (stdin, bytes) {
                input.write_all(&data).await?;
            }
            Ok::<_, std::io::Error>(())
        },
        child.wait_with_output()
    )?;
    anyhow::ensure!(
        out.status.success() && !out.stdout.is_empty(),
        "FFmpeg не смог прочитать обложку"
    );
    Ok(out.stdout)
}

async fn decode(db: &SqlitePool, art: Art) -> anyhow::Result<Option<i64>> {
    let rgb = frame(db, art, "scale=24:24:flags=area", "rgb24").await?;
    anyhow::ensure!(rgb.len() == 24 * 24 * 3, "Неверный размер обложки");
    Ok(hue(&rgb))
}

async fn pass(s: &App) -> anyhow::Result<()> {
    let rows=sqlx::query_as::<_,(String,String,String,bool,Option<String>,Option<String>,bool)>(
        "SELECT f.id,path,f.stamp,json_extract(tags,'$.cover'),r.release,c.source,
        coalesce(c.state='error' AND c.checked<=unixepoch()-3600,0)
        FROM catalog_files f LEFT JOIN release_art r ON r.release=json_extract(metadata,'$.release') AND r.jpeg IS NOT NULL
        LEFT JOIN cover_colors c ON c.file_id=f.id AND c.stamp=f.stamp ORDER BY c.checked").fetch_all(&s.db).await?;
    for (id, path, stamp, embedded, remote, old, retry) in rows {
        let (source, art) = if embedded {
            ("embedded".into(), Art::Embedded(path.into()))
        } else if let Some(p) = catalog::folder_art(Path::new(&path)) {
            let stamp = p
                .metadata()
                .map_err(anyhow::Error::from)
                .and_then(|m| catalog::file_stamp(&m))
                .unwrap_or_default();
            let key = format!("{}:{}", p.display(), stamp);
            (key, Art::Folder(p))
        } else if let Some(key) = remote {
            (format!("remote:{key}"), Art::Remote(key))
        } else {
            ("missing".into(), Art::Missing)
        };
        if !retry && old.as_ref() == Some(&source) {
            continue;
        }
        let (state, color, error) = if matches!(art, Art::Missing) {
            ("missing", None, None)
        } else {
            match timeout(Duration::from_secs(25), decode(&s.db, art)).await {
                Ok(Ok(Some(h))) => ("color", Some(h), None),
                Ok(Ok(None)) => ("neutral", None, None),
                Ok(Err(e)) => ("error", None, Some(e.to_string())),
                Err(_) => ("error", None, Some("Таймаут FFmpeg".into())),
            }
        };
        let mut tx = s.db.begin().await?;
        sqlx::query("INSERT OR REPLACE INTO cover_colors(file_id,stamp,source,state,hue,error) VALUES(?,?,?,?,?,?)")
        .bind(id).bind(stamp).bind(source).bind(state).bind(color).bind(error).execute(&mut *tx).await?;
        sqlx::query("UPDATE catalog_state SET version=version+1")
            .execute(&mut *tx)
            .await?;
        tx.commit().await?;
        sleep(Duration::from_millis(40)).await;
    }
    Ok(())
}
pub async fn worker(s: App) {
    while *s.scan.lock().await == "running" {
        sleep(Duration::from_secs(1)).await;
    }
    loop {
        let result = pass(&s).await;
        operations::report(&s.db, "Цвет обложек", result.err()).await;
        sleep(Duration::from_secs(15)).await;
    }
}
#[test]
fn palette() {
    assert_eq!(hue(&[0, 153, 204]), Some(195));
    assert_eq!(hue(&[120, 121, 123]), None);
    assert_eq!(hue(&[255, 0, 0]), Some(0));
}
