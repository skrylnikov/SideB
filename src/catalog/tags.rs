use super::*;
use tokio::process::Command;

pub(crate) fn group_artist(tags: &mut Value) -> bool {
    let name = artists::album_artist(tags);
    if name.is_empty()
        || tags["albumArtist"] == name
        || (tags["albumArtist"].as_str().unwrap_or_default().is_empty() && tags["artist"] == name)
    {
        return false;
    }
    tags["groupArtist"] = json!(name);
    true
}

fn tag(tags: &Value, key: &str) -> String {
    tags.as_object()
        .and_then(|o| o.iter().find(|(k, _)| k.eq_ignore_ascii_case(key)))
        .and_then(|(_, v)| v.as_str())
        .unwrap_or_default()
        .trim()
        .to_owned()
}

// Some ID3 writers put CP1251 bytes in fields marked Latin-1. Require
// independent evidence from the path before changing any tags in the file.
fn repair_id3(path: &Path, tags: &mut Value) {
    if tags["format"] != "mp3" {
        return;
    }
    let path = path.to_string_lossy().to_lowercase();
    let mut changes = Vec::new();
    let mut confirmed = false;
    for field in ["title", "artist", "albumArtist", "album", "genre"] {
        let Some(text) = tags[field].as_str() else {
            continue;
        };
        let Some(bytes) = text
            .chars()
            .map(|c| u8::try_from(c).ok())
            .collect::<Option<Vec<_>>>()
        else {
            continue;
        };
        let high = bytes
            .iter()
            .filter(|b| **b >= 0xc0 || matches!(**b, 0xa8 | 0xb8))
            .count();
        if high == 0 {
            continue;
        }
        let Some(decoded) =
            encoding_rs::WINDOWS_1251.decode_without_bom_handling_and_without_replacement(&bytes)
        else {
            continue;
        };
        let matches_path = path.contains(&decoded.to_lowercase());
        confirmed |= high >= 3 && matches_path;
        // Leave isolated accents in otherwise Latin text intact.
        if matches_path
            || high >= 3 && high * 2 >= text.chars().filter(|c| c.is_alphabetic()).count()
        {
            changes.push((field, decoded.into_owned()));
        }
    }
    if confirmed {
        for (field, value) in changes {
            tags[field] = Value::String(value);
        }
    }
}

#[test]
fn legacy_id3_needs_path_evidence() {
    let path = Path::new("Земфира/CD1/01 - Поцелуи.mp3");
    let mut tags = json!({"format":"mp3","title":"Ïîöåëóè","artist":"Çåìôèðà","albumArtist":"Çåìôèðà","album":"...ëó÷øåå CD1","genre":"Chanson française"});
    let original = tags.clone();
    repair_id3(Path::new("music/01.mp3"), &mut tags);
    assert_eq!(tags, original);
    repair_id3(path, &mut tags);
    assert_eq!(tags["title"], "Поцелуи");
    assert_eq!(tags["artist"], "Земфира");
    assert_eq!(tags["albumArtist"], "Земфира");
    assert_eq!(tags["album"], "...лучшее CD1");
    assert_eq!(tags["genre"], "Chanson française");
    let fixed = tags.clone();
    repair_id3(path, &mut tags);
    assert_eq!(tags, fixed);
}

pub(super) fn infer_path(path: &Path, tags: &mut Value) {
    use regex::Regex;
    use std::sync::LazyLock;
    static TRACK: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"^([0-9]{1,3})(?:\s*[-–—.]\s*|\s+)(\S.*)$").unwrap());
    static YEAR: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"^(.+?)\s+\(((?:19|20)[0-9]{2})\)(?:\s+\([^()]*,\s*[^()]*[0-9]+\))?$").unwrap()
    });
    static LIVE: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"^((?:19|20)[0-9]{2}-[01][0-9]-[0-3][0-9]) - .+").unwrap());
    let Some(stem) = path.file_stem().and_then(|s| s.to_str()) else {
        return;
    };
    let Some(parts) = TRACK.captures(stem) else {
        return;
    };
    let number = parts[1].trim_start_matches('0');
    let track = tags["track"].as_str().unwrap_or_default();
    if number.is_empty()
        || (!track.is_empty() && track.split('/').next().unwrap().trim_start_matches('0') != number)
    {
        return;
    }
    let folder = path
        .parent()
        .and_then(Path::file_name)
        .and_then(|s| s.to_str())
        .unwrap_or_default();
    let pair = folder
        .split_once(" - ")
        .map(|(a, b)| (a.trim(), b.trim()))
        .filter(|(a, b)| !a.is_empty() && !b.is_empty())
        .and_then(|(prefix, album)| {
            if !prefix.bytes().all(|b| b.is_ascii_digit()) {
                return Some((prefix, album, None));
            }
            // Artist/YYYY - Album. A download root can be a torrent hash.
            if !matches!(prefix.parse::<u16>(), Ok(1900..=2099)) || prefix.len() != 4 {
                return None;
            }
            let artist = path.parent()?.parent()?.file_name()?.to_str()?.trim();
            if !artist.contains(char::is_alphabetic)
                || matches!(
                    artist.to_lowercase().as_str(),
                    "music" | "downloads" | "музыка" | "загрузки"
                )
                || matches!(artist.len(), 40 | 64) && artist.bytes().all(|b| b.is_ascii_hexdigit())
            {
                return None;
            }
            Some((artist, album, Some(prefix)))
        });
    // A bare leading number can be part of a title outside a release directory.
    if pair.is_none() && !stem[parts[1].len()..].starts_with(" - ") {
        return;
    }
    let album_artist = tag(tags, "albumArtist");
    let mut put = |key: &str, value: &str, source: &str| {
        if tag(tags, key).is_empty()
            || (key == "title" && tags["titleFromFilename"] == true && tags["title"] == stem)
        {
            tags[key] = json!(value);
            tags["pathSources"][key] = json!(source);
        }
    };
    put("track", number, "filename");
    put("title", parts[2].trim(), "filename");
    let Some((artist, album, year)) = pair else {
        return;
    };
    if (album_artist.is_empty() || album_artist.to_lowercase() == artist.to_lowercase())
        && !matches!(
            artist.to_lowercase().as_str(),
            "va" | "various artists" | "сборник"
        )
    {
        put("artist", artist, "folder");
    }
    let album = match album.rsplit_once(" [") {
        Some((name, fmt)) if fmt.eq_ignore_ascii_case("flac]") => name,
        _ => album,
    };
    if let Some(year) = year {
        put("album", album, "folder");
        put("date", year, "folder");
    } else if let Some(year) = YEAR.captures(album) {
        put("album", year[1].trim(), "folder");
        put("date", &year[2], "folder");
    } else {
        put("album", album, "folder");
        if let Some(live) = LIVE.captures(album) {
            put("date", &live[1], "folder");
        }
    }
}

#[test]
fn numbered_downloads() {
    for (path, artist, album, title, date) in [
        (
            "Аффинаж/2017 - Сделай Море/02 - Страдать.flac",
            "Аффинаж",
            "Сделай Море",
            "Страдать",
            "2017",
        ),
        (
            "The Beatles - UK EP Collection Vol. 2 (2000) (Dr.Ebbetts, EPC CD045)/02 Baby's In Black.flac",
            "The Beatles",
            "UK EP Collection Vol. 2",
            "Baby's In Black",
            "2000",
        ),
        (
            "Joe Satriani - 2005-04-15 - Showbox, Seattle, WA, SBD [Flac]/03 Cool #9.flac",
            "Joe Satriani",
            "2005-04-15 - Showbox, Seattle, WA, SBD",
            "Cool #9",
            "2005-04-15",
        ),
    ] {
        let path = Path::new(path);
        let mut tags =
            json!({"titleFromFilename":true,"title":path.file_stem().unwrap().to_str().unwrap()});
        infer_path(path, &mut tags);
        assert_eq!(tags["title"], title);
        assert_eq!(tags["artist"], artist);
        assert_eq!(tags["album"], album);
        assert_eq!(tags["date"], date);
    }
    let raw =
        json!({"title":"Tag","artist":"Tagged","album":"Original","track":"03/14","date":"2007"});
    let mut tags = raw.clone();
    infer_path(Path::new("Artist - Album (2000)/03 - Name.flac"), &mut tags);
    assert_eq!(tags, raw);
    for path in [
        "downloads/99 Luftballons.flac",
        "Artist - Album/00 Intro.flac",
        "Artist - Album/1984.flac",
        "downloads/2017 - Album/99 Luftballons.flac",
        "0123456789abcdef0123456789abcdef01234567/2017 - Album/99 Luftballons.flac",
    ] {
        let mut tags = json!({});
        infer_path(Path::new(path), &mut tags);
        assert_eq!(tags, json!({}));
    }
}

#[tokio::test]
async fn backfill_year_folders_after_filename_only_scan() -> anyhow::Result<()> {
    let db = SqlitePool::connect("sqlite::memory:").await?;
    init(&db).await?;
    for n in 1..=9 {
        let tags = json!({"artist":"","album":"","date":"","track":n.to_string(),
            "title":"Song","titleFromFilename":true,"pathSources":{"track":"filename","title":"filename"}});
        sqlx::query("INSERT INTO files(id,path,stamp,tags) VALUES(?,?,'v2',?)")
            .bind(n.to_string())
            .bind(format!("Аффинаж/2017 - Сделай Море/{n:02} - Song.flac"))
            .bind(tags.to_string())
            .execute(&db)
            .await?;
    }
    init(&db).await?;
    let count = sqlx::query_scalar::<_, i64>(
        "SELECT count(*) FROM album_editions WHERE edition=json_array('Сделай Море','Аффинаж')
         AND metadata->>'date'='2017' AND metadata->>'$.pathSources.artist'='folder'
         AND metadata->>'$.pathSources.album'='folder' AND metadata->>'$.pathSources.title'='filename'",
    ).fetch_one(&db).await?;
    assert_eq!(count, 9);
    let version =
        || sqlx::query_scalar::<_, i64>("SELECT version FROM catalog_state").fetch_one(&db);
    let before = version().await?;
    init(&db).await?;
    assert_eq!(version().await?, before);
    Ok(())
}

fn participants(path: &Path) -> Option<(Vec<String>, Vec<String>)> {
    use lofty::{config::ParseOptions, prelude::*, probe::Probe};
    let file = Probe::open(path)
        .ok()?
        .options(
            ParseOptions::new()
                .read_properties(false)
                .read_cover_art(false),
        )
        .read()
        .ok()?;
    let tag = file.primary_tag().or_else(|| file.first_tag())?;
    let composers: Vec<_> = tag
        .get_strings(&ItemKey::Composer)
        .flat_map(|s| s.split(['\0', ';']))
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_owned)
        .collect();
    for k in [ItemKey::TrackArtists, ItemKey::TrackArtist] {
        let names: Vec<_> = tag
            .get_strings(&k)
            .flat_map(|s| s.split('\0'))
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_owned)
            .collect();
        if names.len() > 1 {
            return Some((names, composers));
        }
    }
    Some((vec![], composers))
}

pub(crate) async fn inspect(path: &Path) -> anyhow::Result<Value> {
    Ok(probe(path).await?.0)
}

pub(super) async fn probe(path: &Path) -> anyhow::Result<(Value, Value)> {
    let output = tokio::time::timeout(
        std::time::Duration::from_secs(30),
        Command::new("ffprobe")
            .kill_on_drop(true)
            .args([
                "-v",
                "error",
                "-format_whitelist",
                "mp3,flac,ogg,mov,mp4,m4a,3gp,3g2,mj2,ape,wv,wav",
                "-protocol_whitelist",
                "file",
                "-show_format",
                "-show_streams",
                "-show_chapters",
                "-of",
                "json",
            ])
            .arg(path)
            .output(),
    )
    .await??;
    let data: Value = serde_json::from_slice(&output.stdout)?;
    let streams = data["streams"]
        .as_array()
        .ok_or_else(|| anyhow::anyhow!("no streams"))?;
    anyhow::ensure!(
        streams.iter().any(|s| s["codec_type"] == "audio"),
        "no audio"
    );
    let f = &data["format"];
    let audio = streams.iter().find(|s| s["codec_type"] == "audio").unwrap();
    let t = if audio["codec_name"] == "opus" {
        &audio["tags"]
    } else {
        &f["tags"]
    };
    let mut title = tag(t, "title");
    let title_from_filename = title.is_empty();
    if title_from_filename {
        title = path
            .file_stem()
            .unwrap_or_default()
            .to_string_lossy()
            .into_owned()
    }
    let mut tags = json!({
        "title": title, "titleFromFilename":title_from_filename, "artist": tag(t,"artist"), "album": tag(t,"album"),
        "albumArtist": tag(t,"album_artist"), "track": tag(t,"track"), "disc": tag(t,"disc"),
        "date": tag(t,"date"), "genre":tag(t,"genre"),
        "recording": tag(t,"musicbrainz_trackid"), "release": tag(t,"musicbrainz_albumid"),
        "artistIds": tag(t,"musicbrainz_artistid"), "albumArtistIds": tag(t,"musicbrainz_albumartistid"),
        "releaseGroup": tag(t,"musicbrainz_releasegroupid"),
        "cover": streams.iter().any(|s|s["disposition"]["attached_pic"]==1),
        "codec":audio["codec_name"],"bitrate":audio["bit_rate"].as_str().or_else(|| f["bit_rate"].as_str()).and_then(|b|b.parse::<u64>().ok()),
        "format": path.extension().unwrap().to_string_lossy().to_lowercase(),
        "duration": f["duration"].as_str().unwrap_or("0").parse::<f64>().unwrap_or_default()
    });
    repair_id3(path, &mut tags);
    let file = path.to_owned();
    let (names, mut composers) = tokio::task::spawn_blocking(move || participants(&file))
        .await
        .unwrap_or_default()
        .unwrap_or_default();
    if tags["artist"] == "" && !names.is_empty() {
        tags["artist"] = json!(names.join("; "));
    }
    if composers.is_empty() {
        composers = tag(t, "composer")
            .split(';')
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_owned)
            .collect();
    }
    tags["tagComposers"] = json!(composers);
    tags["tagArtist"] = tags["artist"].clone();
    tags["tagArtists"] = json!(names);
    infer_path(path, &mut tags);
    group_artist(&mut tags);
    Ok((tags, data))
}
