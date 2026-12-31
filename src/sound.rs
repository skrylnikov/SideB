// A short mono excerpt is enough for relative brightness and attack density.
// Keep only the score, never the PCM.
use crate::{cue, operations};
use sqlx::SqlitePool;
use std::{path::Path, time::Duration};
use tokio::{
    process::Command,
    time::{sleep, timeout},
};

fn energy(pcm: &[u8]) -> Option<f64> {
    let samples: Vec<_> = pcm
        .chunks_exact(2)
        .map(|p| i16::from_le_bytes([p[0], p[1]]) as f64 / 32768.)
        .collect();
    if samples.is_empty() {
        return None;
    }
    let mut last = 0.;
    let mut attacks = 0.;
    let mut power = 0.;
    let mut high = 0.;
    for frame in samples.chunks(400) {
        let sum = frame.iter().map(|x| x * x).sum::<f64>();
        high += frame.windows(2).map(|w| (w[1] - w[0]).powi(2)).sum::<f64>();
        power += sum;
        let rms = (sum / frame.len() as f64).sqrt();
        attacks += (rms - last).max(0.);
        last = rms;
    }
    let loudness = (power / samples.len() as f64).sqrt();
    let brightness = (high / power.max(1e-8)).sqrt();
    let pulse = attacks / (samples.len() as f64 / 400.) / loudness.max(0.001);
    Some(
        (0.4 * (loudness * 5.).min(1.) + 0.35 * brightness.min(1.) + 0.25 * (pulse * 4.).min(1.))
            .clamp(0., 1.),
    )
}
async fn sample(path: &Path, duration: f64) -> anyhow::Result<f64> {
    anyhow::ensure!(
        cue::source(path).canonicalize()? == cue::source(path),
        "Путь к файлу изменился"
    );
    let mut cmd = Command::new("ffmpeg");
    cmd.kill_on_drop(true).args([
        "-nostdin",
        "-v",
        "error",
        "-threads",
        "1",
        "-protocol_whitelist",
        "file",
        "-format_whitelist",
        "mp3,flac,ogg,mov,mp4,m4a,3gp,3g2,mj2,ape,wv,wav",
    ]);
    cue::input(&mut cmd, path, (duration - 20.).max(0.) * 0.4).args([
        "-vn", "-t", "20", "-ac", "1", "-ar", "8000", "-f", "s16le", "pipe:1",
    ]);
    let out = timeout(Duration::from_secs(30), cmd.output())
        .await
        .map_err(|_| anyhow::anyhow!("Таймаут FFmpeg"))??;
    anyhow::ensure!(out.status.success(), "FFmpeg не смог декодировать звук");
    energy(&out.stdout).ok_or_else(|| anyhow::anyhow!("Недостаточно аудиоданных"))
}
async fn batch(db: &SqlitePool) -> anyhow::Result<bool> {
    let rows = sqlx::query_as::<_, (String, String, String, f64)>(
        "SELECT id,path,stamp,CAST(coalesce(json_extract(tags,'$.duration'),0) AS REAL)
     FROM files WHERE available=1 AND (json_type(tags,'$.energy') IS NULL OR (json_type(tags,'$.energy')='null' AND coalesce(json_extract(tags,'$.audioRetry'),0)<=unixepoch())) ORDER BY json_type(tags,'$.energy') LIMIT 32",
    )
    .fetch_all(db)
    .await?;
    if rows.is_empty() {
        return Ok(false);
    }
    for (id, path, stamp, duration) in rows {
        let value = sample(Path::new(&path), duration).await;
        let error = value.as_ref().err().map(|e| e.to_string());
        sqlx::query("UPDATE files SET tags=json_set(tags,'$.energy',?,'$.audioError',?,'$.audioRetry',unixepoch()+3600) WHERE id=? AND stamp=? AND available=1")
            .bind(value.ok()).bind(error).bind(id).bind(stamp).execute(db).await?;
        sleep(Duration::from_millis(100)).await;
    }
    Ok(true)
}
pub async fn worker(db: SqlitePool) {
    loop {
        let result = batch(&db).await;
        match result {
            Ok(true) => continue,
            Ok(false) => operations::report(&db, "Анализ звука", None).await,
            Err(e) => operations::report(&db, "Анализ звука", Some(e)).await,
        }
        sleep(Duration::from_secs(10)).await;
    }
}
#[test]
fn silent_and_loud() {
    assert_eq!(energy(&[]), None);
    assert_eq!(energy(&[0; 800]), Some(0.));
    assert!(energy(&[0, 100, 0, 156].repeat(400)).unwrap() > 0.7);
}

// Keep analysis separate from the transcoding lock so a scan cannot block playback.
static SCANNER: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

fn levels(stderr: &str) -> Option<(f64, f64)> {
    let metric = |key: &str| {
        stderr
            .lines()
            .rev()
            .filter(|line| line.starts_with("[Parsed_replaygain_"))
            .find_map(|line| {
                line.split_once(key)?
                    .1
                    .split_whitespace()
                    .next()?
                    .parse::<f64>()
                    .ok()
            })
            .filter(|value| value.is_finite())
    };
    let peak = metric("track_peak =")?;
    let db = metric("track_gain =")?;
    (peak >= 0.).then_some((if peak == 0. { 0. } else { db }, peak))
}

pub async fn gain(
    db: &SqlitePool,
    id: &str,
    stamp: &str,
    path: &Path,
) -> anyhow::Result<serde_json::Value> {
    let cached = || {
        sqlx::query_as::<_, (f64, f64)>(
            "SELECT db,peak FROM track_gain WHERE file_id=? AND stamp=?",
        )
        .bind(id)
        .bind(stamp)
        .fetch_optional(db)
    };
    let response = |(db, peak): (f64, f64)| serde_json::json!({"db":db,"peak":peak});
    if let Some(pair) = cached().await? {
        return Ok(response(pair));
    }
    let _guard = SCANNER.lock().await;
    if let Some(pair) = cached().await? {
        return Ok(response(pair));
    }
    let output = timeout(
        Duration::from_secs(60),
        cue::input(
            Command::new("ffmpeg").kill_on_drop(true).args([
                "-hide_banner",
                "-nostats",
                "-nostdin",
                "-threads",
                "1",
                "-protocol_whitelist",
                "file",
                "-format_whitelist",
                "mp3,flac,ogg,mov,mp4,m4a,3gp,3g2,mj2,ape,wv,wav",
            ]),
            path,
            0.,
        )
        .args(["-map", "0:a:0", "-af", "replaygain", "-f", "null", "-"])
        .output(),
    )
    .await??;
    anyhow::ensure!(output.status.success(), "ReplayGain analysis failed");
    let pair = levels(&String::from_utf8_lossy(&output.stderr))
        .ok_or_else(|| anyhow::anyhow!("No ReplayGain measurements"))?;
    sqlx::query("INSERT INTO track_gain(file_id,stamp,db,peak) VALUES(?,?,?,?) ON CONFLICT(file_id) DO UPDATE SET stamp=excluded.stamp,db=excluded.db,peak=excluded.peak")
        .bind(id).bind(stamp).bind(pair.0).bind(pair.1).execute(db).await?;
    Ok(response(pair))
}

#[test]
fn gain_parser() {
    let lines = "[Parsed_replaygain_0 @ 0x0] track_gain = -7.21 dB\n[Parsed_replaygain_0 @ 0x0] track_peak = 1.01";
    assert_eq!(levels(lines), Some((-7.21, 1.01)));
    assert_eq!(levels(&lines.replace("1.01", "0.0")), Some((0., 0.)));
    assert_eq!(levels(&lines.replace("-7.21", "NaN")), None);
    assert_eq!(levels("track_gain = -3.4"), None);
}

// Full-track RMS windows, including both channels. Keep only the display envelope.
static WAVE_SCAN: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());
fn envelope(data: &[u8]) -> anyhow::Result<Vec<u8>> {
    let levels: Vec<_> = std::str::from_utf8(data)?
        .lines()
        .filter_map(|line| line.strip_prefix("lavfi.astats.Overall.RMS_level="))
        .map(|s| s.parse::<f64>().map(|db| 10f64.powf(db / 10.)))
        .collect::<Result<_, _>>()?;
    anyhow::ensure!(!levels.is_empty(), "Нет отсчётов");
    let n = levels.len().min(384);
    let power: Vec<_> = (0..n)
        .map(|i| {
            let span = &levels[i * levels.len() / n..(i + 1) * levels.len() / n];
            span.iter().sum::<f64>() / span.len() as f64
        })
        .collect();
    let peak = power.iter().copied().fold(1e-12, f64::max);
    Ok(power
        .iter()
        .map(|p| ((p / peak).sqrt() * 255.).round() as u8)
        .collect())
}

pub async fn waveform(
    db: &SqlitePool,
    id: &str,
    stamp: &str,
    path: &Path,
) -> anyhow::Result<Vec<u8>> {
    let cached = || {
        sqlx::query_scalar::<_, Vec<u8>>(
            "SELECT levels FROM track_waveform WHERE file_id=? AND stamp=?",
        )
        .bind(id)
        .bind(stamp)
        .fetch_optional(db)
    };
    if let Some(levels) = cached().await? {
        return Ok(levels);
    }
    let _guard = WAVE_SCAN.lock().await;
    if let Some(levels) = cached().await? {
        return Ok(levels);
    }
    let levels = measure_waveform(path).await?;
    sqlx::query("INSERT INTO track_waveform(file_id,stamp,levels) VALUES(?,?,?) ON CONFLICT(file_id) DO UPDATE SET stamp=excluded.stamp,levels=excluded.levels")
        .bind(id).bind(stamp).bind(&levels).execute(db).await?;
    Ok(levels)
}

// A published rendition must not replace the source waveform in the library cache.
pub(crate) async fn published_waveform(path: &Path) -> anyhow::Result<Vec<u8>> {
    let _guard = WAVE_SCAN.lock().await;
    measure_waveform(path).await
}

async fn measure_waveform(path: &Path) -> anyhow::Result<Vec<u8>> {
    anyhow::ensure!(cue::source(path).canonicalize()? == cue::source(path));
    let mut cmd = Command::new("ffmpeg");
    cue::input(cmd.kill_on_drop(true).args(["-nostdin","-v","error","-threads","1","-protocol_whitelist","file",
      "-format_whitelist","mp3,flac,ogg,mov,mp4,m4a,3gp,3g2,mj2,ape,wv,wav"]),path,0.)
      .args(["-map","0:a:0","-af","aresample=48000,asetnsamples=n=2048:p=0,astats=metadata=1:reset=1:measure_perchannel=none:measure_overall=RMS_level,ametadata=print:key=lavfi.astats.Overall.RMS_level:file=-","-f","null","-"]);
    let out = timeout(Duration::from_secs(60), cmd.output()).await??;
    anyhow::ensure!(out.status.success(), "Ошибка анализа формы волны");
    envelope(&out.stdout)
}

#[test]
fn waveform_tracks_amplitude() {
    let input = ["-inf", "-12", "-6"]
        .map(|v| format!("lavfi.astats.Overall.RMS_level={v}\n"))
        .concat();
    assert_eq!(envelope(input.as_bytes()).unwrap(), [0, 128, 255]);
    assert!(envelope(b"").is_err());
}
