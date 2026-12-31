//! A virtual child of a regular file cannot collide with a real directory entry.
//! Keep ranges in microseconds so all consumers use the same FFmpeg boundaries.
use anyhow::{Context, Result, ensure};
use serde_json::{Value, json};
use std::path::{Path, PathBuf};
use tokio::process::Command;

fn range(path: &Path) -> Option<(u64, u64)> {
    let name = path.file_stem()?.to_str()?.strip_prefix(".sideb-cue-")?;
    let (_, times) = name.split_once('-')?;
    let (a, b) = times.split_once('-')?;
    let (start, end) = (a.parse().ok()?, b.parse().ok()?);
    (start < end && path.parent()?.is_file()).then_some((start, end))
}

pub fn source(path: &Path) -> &Path {
    if range(path).is_some() {
        path.parent().unwrap()
    } else {
        path
    }
}

pub fn input<'a>(cmd: &'a mut Command, path: &Path, offset: f64) -> &'a mut Command {
    if let Some((a, b)) = range(path) {
        let start = a.saturating_add((offset * 1e6).round() as u64);
        cmd.args([
            "-ss",
            &format!("{start}us"),
            "-t",
            &format!("{}us", b.saturating_sub(start)),
            "-i",
        ])
        .arg(path.parent().unwrap())
    } else {
        if offset > 0. {
            cmd.arg("-ss").arg(offset.to_string());
        }
        cmd.arg("-i").arg(path)
    }
}

pub fn current(path: &Path, stamp: &str) -> bool {
    let file = source(path);
    let expected = if file != path {
        stamp.split_once("-cue-").map_or(stamp, |v| v.0)
    } else {
        stamp
    };
    file.canonicalize().is_ok_and(|p| p == file)
        && file
            .metadata()
            .ok()
            .and_then(|m| crate::catalog::file_stamp(&m).ok())
            .as_deref()
            == Some(expected)
}

#[derive(Default)]
struct Track {
    number: u8,
    title: String,
    artist: String,
    start: Option<u64>,
}
#[derive(Default)]
pub struct Sheet {
    pub digest: String,
    album: Track,
    tracks: Vec<Track>,
    date: String,
    disc: String,
}

fn time(value: &str) -> Result<u64> {
    let mut fields = value.split(':');
    let mut field = || -> Result<u64> { Ok(fields.next().context("missing CUE time")?.parse()?) };
    let (m, s, f) = (field()?, field()?, field()?);
    ensure!(
        m < 10000 && s < 60 && f < 75 && fields.next().is_none(),
        "invalid CUE time"
    );
    Ok((((m * 60 + s) * 75 + f) * 1_000_000 + 37) / 75)
}

fn parse(text: &str) -> Result<Option<(String, Sheet)>> {
    let mut sheet = Sheet::default();
    let mut file = None;
    for line in text.trim_start_matches('\u{feff}').lines() {
        let Some((key, value)) = line.trim().split_once(char::is_whitespace) else {
            continue;
        };
        let value = value.trim();
        let mut words = value.split_whitespace();
        let track = sheet.tracks.last_mut().unwrap_or(&mut sheet.album);
        match key.to_ascii_uppercase().as_str() {
            "FILE" => {
                // Multi-file track rips are handled by the normal scanner.
                if file.is_some() {
                    return Ok(None);
                }
                let (name, _) = value
                    .rsplit_once(char::is_whitespace)
                    .context("invalid FILE")?;
                let name = name.trim().trim_matches('"');
                ensure!(
                    !name.contains(['/', '\\']) && !name.is_empty(),
                    "expected local CUE filename"
                );
                file = Some(name.to_owned());
            }
            "TRACK" => {
                let number = words.next().context("missing track")?.parse()?;
                ensure!(
                    number > track.number
                        && number <= 99
                        && words
                            .next()
                            .is_some_and(|s| s.eq_ignore_ascii_case("audio")),
                    "invalid AUDIO track"
                );
                sheet.tracks.push(Track {
                    number,
                    ..Default::default()
                });
            }
            "TITLE" => track.title = value.trim_matches('"').to_owned(),
            "PERFORMER" => track.artist = value.trim_matches('"').to_owned(),
            "INDEX" if words.next() == Some("01") => {
                ensure!(
                    track.number > 0 && track.start.is_none(),
                    "unexpected INDEX 01"
                );
                track.start = Some(time(words.next().context("missing INDEX time")?)?);
            }
            "REM" => match words
                .next()
                .unwrap_or_default()
                .to_ascii_uppercase()
                .as_str()
            {
                "DATE" => sheet.date = words.next().unwrap_or_default().trim_matches('"').into(),
                "DISCNUMBER" => {
                    sheet.disc = words.next().unwrap_or_default().trim_matches('"').into()
                }
                _ => {}
            },
            _ => {}
        }
    }
    if sheet.tracks.len() < 2 {
        return Ok(None);
    }
    Ok(Some((file.context("missing FILE")?, sheet)))
}

pub fn read(path: &Path) -> Result<Option<(PathBuf, Sheet)>> {
    use std::io::Read;
    ensure!(path.canonicalize()? == path, "invalid CUE path");
    let mut bytes = Vec::new();
    std::fs::File::open(path)?
        .take(1024 * 1024 + 1)
        .read_to_end(&mut bytes)?;
    ensure!(bytes.len() <= 1024 * 1024, "CUE too large");
    let text = match std::str::from_utf8(&bytes) {
        Ok(s) => s.into(),
        Err(_) => encoding_rs::WINDOWS_1251.decode(&bytes).0,
    };
    let Some((file, mut sheet)) = parse(&text)? else {
        return Ok(None);
    };
    use sha2::{Digest, Sha256};
    sheet.digest = format!(
        "{:x}",
        Sha256::digest(text.trim_start_matches('\u{feff}').replace("\r\n", "\n"))
    )[..16]
        .to_owned();
    let stem = Path::new(&file)
        .file_stem()
        .context("invalid FILE")?
        .to_string_lossy()
        .to_lowercase();
    let mut candidates = vec![];
    for e in path.parent().unwrap().read_dir()? {
        let e = e?;
        let p = e.path();
        if p.extension().is_some_and(|x| {
            matches!(
                x.to_ascii_lowercase().to_str(),
                Some("flac" | "wav" | "ape" | "wv")
            )
        }) && p
            .file_stem()
            .is_some_and(|x| x.to_string_lossy().to_lowercase() == stem)
            && e.file_type()?.is_file()
        {
            if e.file_name().to_string_lossy().to_lowercase() == file.to_lowercase() {
                return Ok(Some((p, sheet)));
            }
            candidates.push(p);
        }
    }
    ensure!(candidates.len() == 1, "missing or ambiguous CUE image");
    Ok(Some((candidates.pop().unwrap(), sheet)))
}

pub fn embedded(data: &Value) -> Result<Option<Sheet>> {
    if let Some(tags) = data["format"]["tags"].as_object()
        && let Some((_, v)) = tags
            .iter()
            .find(|(k, _)| k.eq_ignore_ascii_case("cuesheet"))
    {
        return Ok(parse(v.as_str().unwrap_or_default())?.map(|(_, s)| s));
    }
    let Some(chapters) = data["chapters"].as_array().filter(|v| v.len() >= 2) else {
        return Ok(None);
    };
    ensure!(chapters.len() <= 99, "too many chapters");
    let mut sheet = Sheet::default();
    for (i, c) in chapters.iter().enumerate() {
        let seconds: f64 = c["start_time"]
            .as_str()
            .context("missing chapter start")?
            .parse()?;
        ensure!(seconds.is_finite() && seconds >= 0.);
        sheet.tracks.push(Track {
            number: (i + 1) as u8,
            start: Some((seconds * 1e6).round() as u64),
            title: c["tags"]["title"].as_str().unwrap_or_default().into(),
            ..Default::default()
        });
    }
    Ok(Some(sheet))
}

impl Sheet {
    pub fn split(&self, path: &Path, base: &Value) -> Result<Vec<(String, Value)>> {
        let end = (base["duration"].as_f64().unwrap_or_default() * 1e6).round() as u64;
        let mut rows = vec![];
        for (i, t) in self.tracks.iter().enumerate() {
            let a = t.start.context("missing INDEX 01")?;
            let b = match self.tracks.get(i + 1) {
                Some(next) => next.start.context("missing INDEX 01")?,
                None => end,
            };
            ensure!(
                a < b && b <= end,
                "invalid CUE boundaries for track {}",
                t.number
            );
            let mut tags = base.clone();
            tags.as_object_mut().unwrap().remove("groupArtist");
            if let Some(sources) = tags["pathSources"].as_object_mut() {
                sources.remove("track");
                sources.remove("title");
            }
            tags["recording"] = json!("");
            tags["track"] = json!(t.number.to_string());
            tags["title"] = if t.title.is_empty() {
                json!(format!("Track {:02}", t.number))
            } else {
                json!(t.title)
            };
            tags["titleFromFilename"] = json!(false);
            for (key, value) in [
                ("album", &self.album.title),
                ("albumArtist", &self.album.artist),
                ("artist", &self.album.artist),
                ("artist", &t.artist),
                ("date", &self.date),
                ("disc", &self.disc),
            ] {
                if !value.is_empty() {
                    tags[key] = json!(value);
                    if let Some(sources) = tags["pathSources"].as_object_mut() {
                        sources.remove(key);
                    }
                }
            }
            if tags["album"] == "" {
                tags["album"] = json!(path.file_stem().unwrap().to_string_lossy());
                tags["pathSources"]["album"] = json!("filename");
            }
            tags["tagArtist"] = tags["artist"].clone();
            if tags["artist"] != base["artist"] {
                tags["tagArtists"] = json!([]);
                tags["artistIds"] = json!("");
            }
            tags["duration"] = json!((b - a) as f64 / 1e6);
            tags["format"] = json!("flac");
            tags["codec"] = json!("flac");
            crate::catalog::group_artist(&mut tags);
            let key = path.join(format!(".sideb-cue-{:02}-{a}-{b}.flac", t.number));
            rows.push((key.to_str().context("invalid path")?.to_owned(), tags));
        }
        Ok(rows)
    }
}

#[test]
fn validate_sheet() -> Result<()> {
    let valid = "FILE \"disc.wav\" WAVE\nTRACK 01 AUDIO\nINDEX 01 00:00:00\nTRACK 02 AUDIO\nINDEX 01 00:01:01";
    let base = json!({"duration":2});
    let path = Path::new("disc.flac");
    assert!(parse(&valid.replace("disc", "../disc")).is_err());
    assert!(parse(&valid.replace("01:01", "01:75")).is_err());
    for bad in ["00:00", "02:00"] {
        assert!(
            parse(&valid.replace("01:01", bad))?
                .unwrap()
                .1
                .split(path, &base)
                .is_err()
        );
    }
    let data = json!({"chapters":[{"start_time":"0"},{"start_time":"1.25"}]});
    assert_eq!(
        embedded(&data)?.unwrap().split(path, &base)?[1].1["duration"],
        0.75
    );
    assert!(parse(&format!("{valid}\nFILE \"b.flac\" WAVE"))?.is_none());
    Ok(())
}

#[tokio::test]
async fn embedded_and_sidecar_formats() -> Result<()> {
    use crate::{catalog, quality};
    let temp = tempfile::tempdir()?;
    let db = sqlx::SqlitePool::connect("sqlite::memory:").await?;
    catalog::init(&db).await?;
    for ext in ["flac", "wv", "wav"] {
        let folder = temp.path().join(ext);
        std::fs::create_dir(&folder)?;
        let image = folder.join(format!("disc.{ext}"));
        let sheet = "FILE \"disc.wav\" WAVE\nTRACK 01 AUDIO\nINDEX 01 00:00:00\nTRACK 02 AUDIO\nINDEX 01 00:01:01";
        let mut cmd = Command::new("ffmpeg");
        cmd.args(["-v", "error", "-f", "lavfi", "-i", "anullsrc=r=44100:d=2"]);
        if ext == "flac" {
            cmd.arg("-metadata").arg(format!("CUESHEET={sheet}"));
        } else {
            std::fs::write(folder.join("disc.cue"), sheet)?;
        }
        assert!(cmd.arg(&image).status().await?.success());
        assert_eq!(catalog::scan(&db, &folder).await?, 2, "{ext}");
        let path: String =
            sqlx::query_scalar("SELECT path FROM files WHERE path LIKE ? AND tags->>'track'='2'")
                .bind(format!("%/disc.{ext}/%"))
                .fetch_one(&db)
                .await?;
        let opus = temp.path().join(format!("{ext}.opus"));
        quality::encode(Path::new(&path), &opus, 64).await?;
        let duration = catalog::inspect(&opus).await?["duration"].as_f64().unwrap();
        assert!((duration - 0.987).abs() < 0.01, "{ext}: {duration}");
    }
    Ok(())
}
