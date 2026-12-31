use super::*;
use serde::Serialize;
use sideb_sdk::{Topic, TopicDetails};
use std::collections::HashMap;
use std::path::Path;

const AUDIO_EXTENSIONS: [&str; 13] = [
    "mp3", "flac", "m4a", "aac", "ogg", "opus", "wav", "wv", "ape", "aiff", "dsd", "wma", "alac",
];

#[derive(Clone, Debug)]
struct LibTrack {
    album_raw: String,
    year: Option<u16>,
    number: Option<u16>,
    title: String,
    artist: String,
    tier: Option<u32>,
}

pub struct Library {
    tracks: Vec<LibTrack>,
    by_album: HashMap<String, Vec<usize>>,
}

#[derive(Serialize, Clone, Debug, Default, PartialEq, Eq)]
pub struct LibraryMatch {
    pub total: usize,
    pub owned: usize,
    pub upgrade: usize,
    pub partial: usize,
    #[serde(rename = "ownedAlbums")]
    pub owned_albums: Vec<String>,
}

struct ReleaseAlbum {
    artist: String,
    candidates: Vec<String>,
    tracks: Vec<String>,
}

fn normalize(value: &str) -> String {
    let mut out = String::new();
    let mut gap = false;
    for c in value.chars().flat_map(char::to_lowercase) {
        let c = if c == 'ё' { 'е' } else { c };
        if c.is_alphanumeric() {
            if gap && !out.is_empty() {
                out.push(' ');
            }
            out.push(c);
            gap = false;
        } else {
            gap = true;
        }
    }
    out
}

fn push_unique(out: &mut Vec<String>, value: &str) {
    let value = normalize(value);
    if !value.is_empty() && !out.contains(&value) {
        out.push(value);
    }
}

fn detect_format(text: &str) -> Option<&'static str> {
    text.split(|c: char| !c.is_ascii_alphanumeric())
        .find_map(|token| match token.to_ascii_lowercase().as_str() {
            "flac" | "tr24" => Some("flac"),
            "wav" => Some("wav"),
            "alac" => Some("alac"),
            "ape" => Some("ape"),
            "aiff" => Some("aiff"),
            "dsd" => Some("dsd"),
            "mp3" => Some("mp3"),
            "m4a" => Some("m4a"),
            "aac" => Some("aac"),
            "ogg" => Some("ogg"),
            "opus" => Some("opus"),
            _ => None,
        })
}

fn lossless(format: Option<&str>) -> bool {
    matches!(
        format,
        Some("flac" | "wav" | "alac" | "ape" | "aiff" | "dsd")
    )
}

fn track_tier(format: &str, kbps: Option<u32>) -> Option<u32> {
    if lossless(Some(format)) || lossless(detect_format(format)) {
        return Some(10000);
    }
    let kbps = kbps?;
    Some(match format {
        "m4a" | "aac" => (kbps * 2 / 3).min(160),
        "opus" | "ogg" => kbps.min(9999),
        _ => (kbps / 2).min(160),
    })
}

fn max_bitrate(text: &str) -> Option<u32> {
    let lower = text.to_lowercase();
    let bytes = lower.as_bytes();
    let mut best = None;
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i].is_ascii_digit() && (i == 0 || !bytes[i - 1].is_ascii_digit()) {
            let mut end = i;
            while end < bytes.len() && bytes[end].is_ascii_digit() {
                end += 1;
            }
            let rest = lower[end..].trim_start();
            if ["kbps", "kbit", "кбит", "кб/с"]
                .iter()
                .any(|unit| rest.starts_with(unit))
                && let Ok(value) = lower[i..end].parse::<u32>()
            {
                best = Some(best.map_or(value, |old: u32| old.max(value)));
            }
            i = end;
        } else {
            i += 1;
        }
    }
    best
}

pub fn incoming_tier(format: Option<&str>, quality: Option<&str>) -> Option<u32> {
    let format_text = format.unwrap_or("");
    let quality_text = quality.unwrap_or("");
    let format = detect_format(format_text).or_else(|| detect_format(quality_text));
    let lower = quality_text.to_lowercase();
    if lossless(format) || lower.contains("lossless") {
        return Some(10000);
    }
    if let Some(kbps) = max_bitrate(quality_text) {
        return track_tier(format.unwrap_or("mp3"), Some(kbps));
    }
    let vbr = lower
        .split(|c: char| !c.is_ascii_alphanumeric())
        .find_map(|token| match token {
            "v0" => Some(245),
            "v1" => Some(225),
            "v2" => Some(190),
            "v3" => Some(160),
            _ => None,
        });
    vbr.and_then(|kbps| track_tier(format.unwrap_or("mp3"), Some(kbps)))
}

fn strip_number_prefix(text: &str) -> &str {
    let text = text.trim();
    let digits = text.bytes().take_while(u8::is_ascii_digit).count();
    if digits == 0 || digits > 4 {
        return text;
    }
    let rest = &text[digits..];
    let trimmed = rest.trim_start_matches([' ', '.', ')', ']', '-', '_', ':']);
    if trimmed.len() == rest.len() && !rest.starts_with(' ') {
        text
    } else {
        trimmed
    }
}

fn strip_duration(text: &str) -> &str {
    let text = text.trim_end();
    let Some(inner) = text.strip_suffix(')') else {
        return text;
    };
    let Some(open) = text.rfind('(') else {
        return text;
    };
    let inside = &inner[open + 1..];
    if !inside.is_empty()
        && inside.contains(':')
        && inside
            .chars()
            .all(|c| c.is_ascii_digit() || c == ':' || c == ' ')
    {
        text[..open].trim_end()
    } else {
        text
    }
}

fn metadata_group(group: &str) -> bool {
    let lower = group.to_lowercase();
    group.bytes().any(|b| b.is_ascii_digit())
        || [
            "flac", "mp3", "lossless", "lossy", "tracks", "image", ".cue", "web", "kbps",
        ]
        .iter()
        .any(|word| lower.contains(word))
}

fn strip_metadata_groups(mut text: &str) -> &str {
    loop {
        let trimmed = text.trim_end();
        let Some(last) = trimmed.chars().last() else {
            break;
        };
        let open = match last {
            ')' => '(',
            ']' => '[',
            _ => break,
        };
        let Some(pos) = trimmed.rfind(open) else {
            break;
        };
        if !metadata_group(&trimmed[pos + 1..trimmed.len() - 1]) {
            break;
        }
        text = trimmed[..pos].trim_end();
    }
    text
}

fn album_candidates(raw: &str) -> Vec<String> {
    let mut out = Vec::new();
    let trimmed = raw.trim();
    let without_duration = strip_duration(trimmed);
    let bases = [
        trimmed,
        without_duration,
        strip_number_prefix(without_duration),
        strip_metadata_groups(strip_number_prefix(without_duration)),
    ];
    for base in bases {
        push_unique(&mut out, base);
        for (pos, _) in base.match_indices(" - ") {
            let tail = base[pos + 3..].trim();
            push_unique(&mut out, strip_duration(tail));
            push_unique(&mut out, strip_metadata_groups(strip_number_prefix(tail)));
        }
    }
    out
}

fn track_candidates(raw: &str) -> Vec<String> {
    let mut out = Vec::new();
    let trimmed = raw.trim();
    let without_duration = strip_duration(trimmed);
    for base in [
        trimmed,
        without_duration,
        strip_number_prefix(without_duration),
    ] {
        push_unique(&mut out, base);
        for (pos, _) in base.match_indices(" - ") {
            push_unique(&mut out, &base[pos + 3..]);
        }
    }
    out
}

fn is_album_heading(line: &str) -> bool {
    let text = line.trim_start();
    text.len() > 7 && text.as_bytes()[..4].iter().all(u8::is_ascii_digit) && &text[4..7] == " - "
}

fn is_numbered_track(line: &str) -> bool {
    let text = line.trim_start();
    let digits = text.bytes().take_while(u8::is_ascii_digit).count();
    if digits == 0 || digits > 3 {
        return false;
    }
    let rest = &text[digits..];
    rest.starts_with('.')
        || rest.starts_with(')')
        || rest.starts_with('-')
        || rest.starts_with(' ')
        || rest.starts_with('_')
}

fn is_disc_heading(line: &str) -> bool {
    let lower = line.trim().to_lowercase();
    (lower.starts_with("cd ") || lower.starts_with("disc ") || lower.starts_with("диск "))
        && lower.len() < 40
}

fn audio_path(path: &Path) -> bool {
    path.extension()
        .and_then(|e| e.to_str())
        .is_some_and(|ext| AUDIO_EXTENSIONS.contains(&ext.to_ascii_lowercase().as_str()))
}

fn artist_prefix(name: &str) -> Option<String> {
    let (artist, album) = name.rsplit_once(" - ")?;
    (!artist.trim().is_empty() && !album.trim().is_empty()).then(|| artist.trim().to_owned())
}

fn release_albums(details: &TopicDetails) -> Vec<ReleaseAlbum> {
    let topic_artist = details.artist.as_deref().map(normalize).unwrap_or_default();
    let mut albums: Vec<ReleaseAlbum> = Vec::new();
    let mut headed = false;
    let mut open = true;
    for line in &details.tracks {
        if is_album_heading(line) {
            headed = true;
            open = true;
            let name = strip_duration(line.trim_start()[7..].trim());
            let artist = artist_prefix(name);
            albums.push(ReleaseAlbum {
                artist: artist
                    .as_deref()
                    .map(normalize)
                    .filter(|a| !a.is_empty())
                    .unwrap_or_else(|| topic_artist.clone()),
                candidates: album_candidates(name),
                tracks: Vec::new(),
            });
        } else if is_disc_heading(line) {
            continue;
        } else if is_numbered_track(line) && open {
            if let Some(album) = albums.last_mut() {
                album.tracks.push(line.clone());
            }
        } else {
            open = false;
        }
    }
    if headed {
        return albums;
    }
    let name = details.album.as_deref().unwrap_or("").trim();
    let candidates = album_candidates(name);
    if candidates.is_empty() {
        return Vec::new();
    }
    vec![ReleaseAlbum {
        artist: topic_artist,
        candidates,
        tracks: details.tracks.clone(),
    }]
}

impl Library {
    pub async fn load(db: &SqlitePool) -> anyhow::Result<Self> {
        let rows = sqlx::query_scalar::<_, String>("SELECT metadata FROM catalog_files")
            .fetch_all(db)
            .await?;
        let mut library = Self {
            tracks: Vec::new(),
            by_album: HashMap::new(),
        };
        for row in rows {
            let value: Value = serde_json::from_str(&row)?;
            let album_raw = value["album"].as_str().unwrap_or("").trim();
            let album = normalize(album_raw);
            let title = normalize(value["title"].as_str().unwrap_or(""));
            if album.is_empty() || title.is_empty() {
                continue;
            }
            let artist = normalize(
                value["albumArtist"]
                    .as_str()
                    .filter(|s| !s.trim().is_empty())
                    .or_else(|| value["artist"].as_str())
                    .unwrap_or(""),
            );
            let format = value["format"].as_str().unwrap_or("").to_ascii_lowercase();
            let bitrate = value["bitrate"]
                .as_u64()
                .or_else(|| value["bitrate"].as_f64().map(|n| n as u64));
            let tier = track_tier(&format, bitrate.map(|b| (b as f64 / 1000.0).round() as u32));
            let index = library.tracks.len();
            library.tracks.push(LibTrack {
                album_raw: album_raw.to_owned(),
                year: value["date"]
                    .as_str()
                    .and_then(|d| d.get(..4))
                    .and_then(|v| v.parse().ok()),
                number: value["track"]
                    .as_str()
                    .and_then(|v| v.split('/').next())
                    .and_then(|n| n.parse().ok()),
                title,
                artist,
                tier,
            });
            library.by_album.entry(album).or_default().push(index);
        }
        Ok(library)
    }

    fn album_indices(&self, candidates: &[String], artist: &str) -> Vec<usize> {
        let mut indices = Vec::new();
        for candidate in candidates {
            if let Some(list) = self.by_album.get(candidate) {
                for &index in list {
                    if !indices.contains(&index) {
                        indices.push(index);
                    }
                }
            }
        }
        if !artist.is_empty() {
            indices.retain(|&index| self.tracks[index].artist == artist);
        }
        indices
    }

    fn track_match(&self, indices: &[usize], candidates: &[String]) -> Option<Option<u32>> {
        let mut found = false;
        let mut best: Option<u32> = None;
        for &index in indices {
            let track = &self.tracks[index];
            if candidates.contains(&track.title) {
                found = true;
                if let Some(tier) = track.tier {
                    best = Some(best.map_or(tier, |current| current.max(tier)));
                }
            }
        }
        found.then_some(best)
    }

    pub fn match_topic(&self, topic: &Topic) -> LibraryMatch {
        let candidates = album_candidates(topic.album.as_deref().unwrap_or(""));
        if candidates.is_empty() {
            return LibraryMatch::default();
        }
        let artist = topic.artist.as_deref().map(normalize).unwrap_or_default();
        let incoming = incoming_tier(topic.format.as_deref(), topic.quality.as_deref());
        let mut indices = self.album_indices(&candidates, &artist);
        if let Some(y) = topic.year.as_deref().and_then(|v| v.parse::<u16>().ok()) {
            indices.retain(|i| self.tracks[*i].year.is_none_or(|year| year == y));
        }
        let mut result = LibraryMatch {
            total: 1,
            ..LibraryMatch::default()
        };
        if indices.is_empty() {
            return result;
        }
        let display = self.tracks[indices[0]].album_raw.clone();
        let owned = incoming.is_some_and(|incoming| {
            indices
                .iter()
                .all(|&index| self.tracks[index].tier.is_some_and(|tier| tier >= incoming))
        });
        if owned {
            result.owned = 1;
            result.owned_albums.push(display);
        } else {
            result.upgrade = 1;
        }
        result
    }

    pub fn match_details(&self, details: &TopicDetails) -> LibraryMatch {
        let albums = release_albums(details);
        let mut result = LibraryMatch {
            total: albums.len(),
            ..LibraryMatch::default()
        };
        let incoming = incoming_tier(details.format.as_deref(), details.quality.as_deref());
        for album in albums {
            let mut indices = self.album_indices(&album.candidates, &album.artist);
            if result.total == 1
                && let Some(y) = details.year.as_deref().and_then(|v| v.parse::<u16>().ok())
            {
                indices.retain(|i| self.tracks[*i].year.is_none_or(|year| year == y));
            }
            if indices.is_empty() {
                continue;
            }
            let numbered: Vec<&String> = album
                .tracks
                .iter()
                .filter(|line| is_numbered_track(line))
                .collect();
            let entries: Vec<&String> = if numbered.is_empty() {
                album
                    .tracks
                    .iter()
                    .filter(|line| !is_disc_heading(line) && !is_album_heading(line))
                    .collect()
            } else {
                numbered
            };
            if entries.is_empty() || album.artist.is_empty() {
                result.partial += 1;
                continue;
            }
            let mut found = 0;
            let mut good = 0;
            for line in entries {
                let candidates = track_candidates(line);
                if let Some(tier) = self.track_match(&indices, &candidates) {
                    found += 1;
                    if incoming.is_some_and(|incoming| tier.is_some_and(|tier| tier >= incoming)) {
                        good += 1;
                    }
                }
            }
            let total = album
                .tracks
                .iter()
                .filter(|line| is_numbered_track(line))
                .count();
            let total = if total == 0 {
                album
                    .tracks
                    .iter()
                    .filter(|line| !is_disc_heading(line) && !is_album_heading(line))
                    .count()
            } else {
                total
            };
            if found == total && total > 0 && good == total {
                result.owned += 1;
                result
                    .owned_albums
                    .push(self.tracks[indices[0]].album_raw.clone());
            } else if found == total && total > 0 {
                result.upgrade += 1;
            } else if found > 0 {
                result.partial += 1;
            }
        }
        result
    }

    fn file_tier(&self, path: &Path) -> Option<u32> {
        let parent = path.parent()?;
        let folder = parent.file_name()?.to_str()?;
        let stem = path.file_stem()?.to_str()?;
        let title = normalize(strip_number_prefix(stem));
        let number = stem
            .split(|c: char| !c.is_ascii_digit())
            .next()?
            .parse::<u16>()
            .ok();
        let year = folder
            .get(..4)
            .and_then(|v| v.parse::<u16>().ok())
            .filter(|n| (1900..=2099).contains(n));
        let labels: Vec<_> = parent
            .iter()
            .filter_map(|s| s.to_str())
            .map(|s| normalize(strip_metadata_groups(s)))
            .collect();
        let full = normalize(path.to_str()?);
        let mut keys = album_candidates(folder);
        if year.is_some()
            && folder.as_bytes().get(4) == Some(&b'-')
            && folder.as_bytes().get(7) == Some(&b'-')
            && let Some(tail) = folder.get(10..).filter(|v| v.starts_with(' '))
        {
            push_unique(&mut keys, tail);
        }
        let mut best = None;
        for key in keys {
            let Some(indices) = self.by_album.get(&key) else {
                continue;
            };
            for &i in indices {
                let t = &self.tracks[i];
                let artist = &t.artist;
                if artist.is_empty()
                    || t.title.is_empty()
                    || !(title == t.title || title == format!("{artist} {}", t.title))
                    || (number.is_some() && t.number.is_some() && number != t.number)
                    || (year.is_some() && t.year.is_some() && year != t.year)
                    || !labels
                        .iter()
                        .any(|label| label == artist || label == &format!("{artist} {key}"))
                {
                    continue;
                }
                // Keep editions that only the path identifies as a different version.
                if [
                    "edition",
                    "издание",
                    "bonus",
                    "deluxe",
                    "live",
                    "remaster",
                    "remastered",
                    "remix",
                    "acoustic",
                    "demo",
                    "instrumental",
                    "концерт",
                    "ремикс",
                    "акустика",
                    "цензуры",
                    "цензурой",
                ]
                .iter()
                .any(|marker| {
                    full.split_whitespace().any(|s| s == *marker)
                        && !key
                            .split_whitespace()
                            .chain(t.title.split_whitespace())
                            .any(|s| s == *marker)
                }) {
                    continue;
                }
                best = best.max(t.tier);
            }
        }
        best
    }

    pub fn select_files(&self, paths: &[PathBuf], incoming: Option<u32>) -> Vec<usize> {
        let mut audio_total: HashMap<PathBuf, usize> = HashMap::new();
        let mut audio_skipped: HashMap<PathBuf, usize> = HashMap::new();
        let mut audio_selected = vec![false; paths.len()];
        let mut has_audio = false;
        let mut selected_audio = 0;
        for (index, path) in paths.iter().enumerate() {
            if !audio_path(path) {
                continue;
            }
            has_audio = true;
            let ext = path
                .extension()
                .unwrap()
                .to_string_lossy()
                .to_ascii_lowercase();
            // With no bitrate, only an existing lossless file can safely win.
            let want = if lossless(Some(&ext)) {
                10000
            } else {
                incoming.unwrap_or(10000)
            };
            let skip = self.file_tier(path).is_some_and(|tier| tier >= want);
            audio_selected[index] = !skip;
            if skip {
                if let Some(parent) = path.parent() {
                    let parent = parent.to_path_buf();
                    *audio_skipped.entry(parent).or_default() += 1;
                }
            } else {
                selected_audio += 1;
            }
            if let Some(parent) = path.parent() {
                *audio_total.entry(parent.to_path_buf()).or_default() += 1;
            }
        }
        if !has_audio {
            return (0..paths.len()).collect();
        }
        if selected_audio == 0 {
            return Vec::new();
        }
        let mut selected = Vec::new();
        for (index, path) in paths.iter().enumerate() {
            if audio_path(path) {
                if audio_selected[index] {
                    selected.push(index);
                }
                continue;
            }
            let parent = path.parent().map(Path::to_path_buf).unwrap_or_default();
            let all_owned = audio_total.get(&parent).is_some_and(|&total| {
                total > 0 && audio_skipped.get(&parent).copied().unwrap_or(0) == total
            });
            if !all_owned {
                selected.push(index);
            }
        }
        selected
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn library(rows: &[(&str, &str, &str, &str, u32)]) -> Library {
        let mut lib = Library {
            tracks: Vec::new(),
            by_album: HashMap::new(),
        };
        for &(artist, album, title, format, kbps) in rows {
            let album_norm = normalize(album);
            let index = lib.tracks.len();
            lib.tracks.push(LibTrack {
                album_raw: album.to_owned(),
                year: None,
                number: None,
                title: normalize(title),
                artist: normalize(artist),
                tier: track_tier(format, Some(kbps)),
            });
            lib.by_album.entry(album_norm).or_default().push(index);
        }
        lib
    }

    #[test]
    fn compares_quality_tiers() {
        assert_eq!(
            incoming_tier(Some("FLAC (tracks)"), Some("Lossless")),
            Some(10000)
        );
        assert_eq!(
            incoming_tier(Some("MP3 (tracks)"), Some("112-320 kbps")),
            Some(160)
        );
        assert_eq!(incoming_tier(Some("MP3"), Some("128 kbps")), Some(64));
        assert_eq!(incoming_tier(Some("MP3"), Some("320 kbps")), Some(160));
        assert_eq!(track_tier("flac", Some(800)), Some(10000));
        assert_eq!(track_tier("mp3", Some(320)), Some(160));
        assert_eq!(track_tier("mp3", Some(192)), Some(96));
    }

    #[test]
    fn marks_albums_present_in_discography() {
        let lib = library(&[
            ("нексюша", "Киберпанк", "Киберпанк", "mp3", 320),
            (
                "нексюша",
                "Киберпанк",
                "Киберпанк (Acoustic Version)",
                "mp3",
                320,
            ),
            (
                "нексюша",
                "Осторожно, постмодерн II",
                "Биография",
                "mp3",
                320,
            ),
            ("нексюша", "Осторожно, постмодерн II", "ОМСК", "mp3", 320),
        ]);
        let details = TopicDetails {
            id: 1,
            title: "Нексюша - Дискография".into(),
            url: String::new(),
            artist: Some("Нексюша".into()),
            album: Some("Дискография".into()),
            year: None,
            genre: None,
            country: None,
            duration: None,
            label: None,
            format: Some("MP3 (tracks)".into()),
            quality: Some("112-320 kbps".into()),
            tracks: vec![
                "2020 - Осторожно, постмодерн! (20:03)".into(),
                "01. Современное искусство (2:01)".into(),
                "2025 - Киберпанк (05:25)".into(),
                "01. Киберпанк (2:46)".into(),
                "02. Киберпанк (Acoustic Version) (2:39)".into(),
                "2026 - Осторожно, постмодерн II (19:16)".into(),
                "01. Биография (2:17)".into(),
                "02. ОМСК (2:48)".into(),
            ],
            magnet: None,
        };
        let matched = lib.match_details(&details);
        assert_eq!(matched.total, 3);
        assert_eq!(matched.owned, 2);
        assert_eq!(
            matched.owned_albums,
            vec!["Киберпанк", "Осторожно, постмодерн II"]
        );

        let mut flac = details;
        flac.format = Some("FLAC (tracks)".into());
        flac.quality = Some("Lossless".into());
        let matched = lib.match_details(&flac);
        assert_eq!(matched.owned, 0);
        assert_eq!(matched.upgrade, 2);
        assert_eq!(matched.partial, 0);
    }

    #[test]
    fn extra_group_does_not_break_previous_album() {
        let lib = library(&[
            ("нексюша", "Хтоника", "Лебединая песня", "mp3", 320),
            ("нексюша", "Хтоника", "Вечная тоска", "mp3", 320),
        ]);
        let details = TopicDetails {
            id: 1,
            title: "Нексюша - Дискография".into(),
            url: String::new(),
            artist: Some("Нексюша".into()),
            album: Some("Дискография".into()),
            year: None,
            genre: None,
            country: None,
            duration: None,
            label: None,
            format: Some("MP3 (tracks)".into()),
            quality: Some("320 kbps".into()),
            tracks: vec![
                "2024 - Хтоника (05:00)".into(),
                "01. Лебединая песня (2:14)".into(),
                "02. Вечная тоска (2:28)".into(),
                "Прочее".into(),
                "01 - Грушевый пирог (112 kbps)".into(),
            ],
            magnet: None,
        };
        let matched = lib.match_details(&details);
        assert_eq!(matched.total, 1);
        assert_eq!(matched.owned, 1);
        assert_eq!(matched.partial, 0);
    }

    #[test]
    fn magnet_without_quality_respects_artist_version_and_upgrades() {
        let lib = library(&[
            ("Band", "Album", "Song", "flac", 900),
            ("Band", "Album", "Other", "mp3", 320),
        ]);
        let paths = [
            "Band [FLAC]/2020 - Album/01 - Song.flac",
            "Band/2020 - Album/02 - Other.flac",
            "Band/2020 - Album/03 - New.flac",
            "Someone - Album/01 - Song.flac",
            "Band - Album/01 - Live - Song.flac",
            "Band/Album (Remastered 2021)/01 - Song.flac",
            "Band/Album/02 - Other.mp3",
        ]
        .map(PathBuf::from);
        assert_eq!(lib.select_files(&paths, None), vec![1, 2, 3, 4, 5, 6]);
        let lib = library(&[("алёна швец.", "//соперница//", "//соперница//", "flac", 961)]);
        let paths = [PathBuf::from(
            "алёна швец.  [FLAC]/2019-01-25  --соперница--/01. алёна швец. - --соперница--.flac",
        )];
        assert!(lib.select_files(&paths, None).is_empty());
    }

    #[test]
    fn skips_owned_album_files_in_torrent() {
        let lib = library(&[
            ("нексюша", "Киберпанк", "Киберпанк", "mp3", 320),
            (
                "нексюша",
                "Киберпанк",
                "Киберпанк (Acoustic Version)",
                "mp3",
                320,
            ),
            ("нексюша", "Хтоника", "Лебединая песня", "mp3", 192),
        ]);
        let incoming = incoming_tier(Some("MP3 (tracks)"), Some("112-320 kbps"));
        let paths: Vec<PathBuf> = [
            "нексюша/01 - Альбомы/2025 - Киберпанк/01 - Киберпанк.mp3",
            "нексюша/01 - Альбомы/2025 - Киберпанк/02 - Киберпанк (Acoustic Version).mp3",
            "нексюша/01 - Альбомы/2025 - Киберпанк/Cover.jpg",
            "нексюша/02 - EP/2024 - Хтоника/01 - Лебединая песня.mp3",
            "Cover.jpg",
        ]
        .into_iter()
        .map(PathBuf::from)
        .collect();
        let selected = lib.select_files(&paths, incoming);
        assert_eq!(selected, vec![3, 4]);
        assert!(lib.select_files(&paths[..3], incoming).is_empty());
    }
}
