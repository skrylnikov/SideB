use scraper::node::Node;
use scraper::{Html, Selector};
use sideb_sdk::*;
pub struct RuTracker {
    pub client: reqwest::Client,
    pub cookie: std::sync::Arc<std::sync::Mutex<String>>,
    pub flaresolverr_url: Option<String>,
    pub byparr_url: Option<String>,
    pub credentials: Option<(String, String)>,
    pub session: tokio::sync::Mutex<Option<String>>,
    pub clearance: tokio::sync::Mutex<Option<(String, String, std::time::Instant)>>,
}
fn encode(value: &str) -> String {
    let (bytes, _, _) = encoding_rs::WINDOWS_1251.encode(value);
    bytes.iter().map(|b| format!("%{b:02X}")).collect()
}
fn nonempty(value: &str) -> Option<String> {
    let value = value.trim();
    (!value.is_empty()).then(|| value.to_owned())
}
fn merge_clearance(cookie: &str, clearance: &str) -> String {
    let mut parts: Vec<_> = cookie
        .split(';')
        .map(str::trim)
        .filter(|p| {
            !p.is_empty()
                && p.split_once('=')
                    .is_some_and(|(name, _)| name.trim() != "cf_clearance")
        })
        .map(str::to_owned)
        .collect();
    parts.push(format!("cf_clearance={clearance}"));
    parts.join("; ")
}
impl RuTracker {
    fn cookie(&self) -> String {
        self.cookie
            .lock()
            .map(|value| value.clone())
            .unwrap_or_else(|e| e.into_inner().clone())
    }
    async fn fetch_via_byparr(&self, endpoint: &str, url: &str) -> anyhow::Result<String> {
        let saved = self.cookie();
        anyhow::ensure!(
            !saved.trim().is_empty(),
            "RuTracker cookie required for Byparr"
        );
        let mut cached = self.clearance.lock().await;
        for attempt in 0..2 {
            let reused = cached
                .as_ref()
                .is_some_and(|(_, _, at)| at.elapsed() < std::time::Duration::from_secs(600));
            if !reused {
                let result: serde_json::Value = self.client.post(endpoint)
            .timeout(std::time::Duration::from_secs(110))
            .json(&serde_json::json!({"cmd":"request.get", "url":"https://rutracker.org/forum/login.php", "maxTimeout":90000}))
            .send().await?.error_for_status()?.json().await?;
                anyhow::ensure!(result["status"] == "ok", "Byparr challenge failed");
                let solution = &result["solution"];
                let user_agent = solution["userAgent"]
                    .as_str()
                    .filter(|v| !v.is_empty())
                    .ok_or_else(|| anyhow::anyhow!("Byparr user agent missing"))?;
                let clearance = solution["cookies"]
                    .as_array()
                    .and_then(|cookies| cookies.iter().find(|c| c["name"] == "cf_clearance"))
                    .and_then(|c| c["value"].as_str())
                    .filter(|v| !v.is_empty())
                    .ok_or_else(|| anyhow::anyhow!("Byparr clearance missing"))?;
                *cached = Some((
                    user_agent.to_owned(),
                    clearance.to_owned(),
                    std::time::Instant::now(),
                ));
            }
            let (user_agent, clearance, _) = cached.as_ref().expect("clearance just acquired");
            let cookie = merge_clearance(&saved, clearance);
            let response = self
                .client
                .get(url)
                .header("user-agent", user_agent)
                .header("cookie", cookie)
                .send()
                .await?;
            let challenged = response.status() == reqwest::StatusCode::FORBIDDEN
                || response
                    .headers()
                    .get("cf-mitigated")
                    .is_some_and(|v| v == "challenge");
            if challenged {
                *cached = None;
                if reused && attempt == 0 {
                    continue;
                }
                anyhow::bail!("RuTracker Cloudflare challenge");
            }
            anyhow::ensure!(response.status().is_success(), "RuTracker session rejected");
            let body = response.bytes().await?;
            let (html, _, _) = encoding_rs::WINDOWS_1251.decode(&body);
            if html.to_ascii_lowercase().contains("<title>just a moment") {
                *cached = None;
                if reused && attempt == 0 {
                    continue;
                }
                anyhow::bail!("RuTracker Cloudflare challenge");
            }
            return Ok(html.into_owned());
        }
        anyhow::bail!("RuTracker Cloudflare challenge")
    }
    async fn login(&self, username: &str, password: &str) -> anyhow::Result<String> {
        let body = format!(
            "login_username={}&login_password={}&login=%E2%F5%EE%E4",
            encode(username),
            encode(password)
        );
        if let Some(endpoint) = &self.flaresolverr_url {
            let result: serde_json::Value = self.client.post(endpoint)
                .json(&serde_json::json!({"cmd":"request.post", "url":"https://rutracker.org/forum/login.php", "postData":body, "maxTimeout":15000}))
                .send().await?.error_for_status()?.json().await?;
            anyhow::ensure!(result["status"] == "ok", "FlareSolverr login failed");
            let cookies = result["solution"]["cookies"]
                .as_array()
                .ok_or_else(|| anyhow::anyhow!("Login cookies missing"))?;
            let cookie = cookies
                .iter()
                .filter_map(|c| Some(format!("{}={}", c["name"].as_str()?, c["value"].as_str()?)))
                .collect::<Vec<_>>()
                .join("; ");
            anyhow::ensure!(
                cookies.iter().any(|c| c["name"] == "bb_session"),
                "RuTracker login failed"
            );
            Ok(cookie)
        } else {
            let response = self
                .client
                .post("https://rutracker.org/forum/login.php")
                .header("content-type", "application/x-www-form-urlencoded")
                .body(body)
                .send()
                .await?;
            anyhow::ensure!(
                response.status().is_success() || response.status().is_redirection(),
                "RuTracker login failed"
            );
            let cookie = response
                .headers()
                .get_all(reqwest::header::SET_COOKIE)
                .iter()
                .filter_map(|v| v.to_str().ok()?.split(';').next())
                .collect::<Vec<_>>()
                .join("; ");
            anyhow::ensure!(
                cookie
                    .split(';')
                    .any(|v| v.trim().starts_with("bb_session=")),
                "RuTracker login failed"
            );
            Ok(cookie)
        }
    }
    async fn fetch_html(&self, url: &str) -> anyhow::Result<String> {
        if let Some(endpoint) = &self.byparr_url {
            let html = self.fetch_via_byparr(endpoint, url).await?;
            anyhow::ensure!(
                !html.contains("name=\"login_username\""),
                "RuTracker login required"
            );
            return Ok(html);
        }
        let cookie = if let Some((username, password)) = &self.credentials {
            let mut session = self.session.lock().await;
            if session.is_none() {
                *session = Some(self.login(username, password).await?);
            }
            session.clone().unwrap()
        } else {
            self.cookie()
        };
        let html = if let Some(endpoint) = &self.flaresolverr_url {
            let cookies: Vec<_> = cookie.split(';').filter_map(|part| {
                let (name, value) = part.trim().split_once('=')?;
                if name.trim().is_empty() { return None; }
                Some(serde_json::json!({"name": name.trim(), "value": value.trim(), "domain": "rutracker.org", "path": "/"}))
            }).collect();
            let result: serde_json::Value = self.client.post(endpoint)
                .json(&serde_json::json!({"cmd": "request.get", "url": url, "maxTimeout": 15000, "cookies": cookies}))
                .send().await?.error_for_status()?.json().await?;
            anyhow::ensure!(result["status"] == "ok", "FlareSolverr request failed");
            anyhow::ensure!(
                result["solution"]["status"]
                    .as_u64()
                    .is_some_and(|s| (200..300).contains(&s)),
                "RuTracker session rejected"
            );
            result["solution"]["response"]
                .as_str()
                .ok_or_else(|| anyhow::anyhow!("FlareSolverr response missing"))?
                .to_owned()
        } else {
            let response = self
                .client
                .get(url)
                .header("cookie", &cookie)
                .send()
                .await?
                .error_for_status()?;
            anyhow::ensure!(response.status().is_success(), "RuTracker session rejected");
            let body = response.bytes().await?;
            let (html, _, _) = encoding_rs::WINDOWS_1251.decode(&body);
            html.into_owned()
        };
        if html.contains("name=\"login_username\"") {
            if self.credentials.is_some() {
                *self.session.lock().await = None;
            }
            anyhow::bail!("RuTracker login required");
        }
        Ok(html)
    }
}
#[derive(Default)]
struct Fields {
    artist: Option<String>,
    album: Option<String>,
    year: Option<String>,
    format: Option<String>,
    quality: Option<String>,
}
#[derive(Default)]
struct Description {
    fields: Fields,
    rip: Option<String>,
    genre: Option<String>,
    country: Option<String>,
    duration: Option<String>,
    label: Option<String>,
    tracks: Vec<String>,
}
const FORMATS: [(&str, &str); 11] = [
    ("flac", "FLAC"),
    ("mp3", "MP3"),
    ("alac", "ALAC"),
    ("aac", "AAC"),
    ("ogg", "OGG"),
    ("wav", "WAV"),
    ("ape", "APE"),
    ("opus", "OPUS"),
    ("aiff", "AIFF"),
    ("dsd", "DSD"),
    ("m4a", "M4A"),
];
fn bracket_groups(text: &str) -> Vec<&str> {
    let mut stack: Vec<(char, usize)> = Vec::new();
    let mut out = Vec::new();
    for (i, c) in text.char_indices() {
        match c {
            '(' | '[' => stack.push((c, i)),
            ')' | ']' => {
                let want = if c == ')' { '(' } else { '[' };
                if let Some(pos) = stack.iter().rposition(|(open, _)| *open == want) {
                    let (_, start) = stack.remove(pos);
                    out.push(&text[start + 1..i]);
                }
            }
            _ => {}
        }
    }
    out
}
fn format_of(text: &str) -> Option<String> {
    text.split(|c: char| !c.is_ascii_alphanumeric())
        .find_map(|token| {
            let lower = token.to_ascii_lowercase();
            FORMATS
                .iter()
                .find(|(name, _)| *name == lower)
                .map(|(_, label)| (*label).to_owned())
        })
}
fn quality_of(text: &str) -> Option<String> {
    let lower = text.to_lowercase();
    if lower.contains("lossless") {
        return Some("Lossless".into());
    }
    if lower.contains("lossy") {
        return Some("Lossy".into());
    }
    let bytes = lower.as_bytes();
    for i in 0..bytes.len() {
        if !bytes[i].is_ascii_digit() || (i > 0 && bytes[i - 1].is_ascii_digit()) {
            continue;
        }
        let mut end = i;
        while end < bytes.len() && bytes[end].is_ascii_digit() {
            end += 1;
        }
        let rest = lower[end..].trim_start();
        if ["kbps", "kbit", "кбит", "кб/с"]
            .iter()
            .any(|unit| rest.starts_with(unit))
        {
            return Some(format!("{} kbps", &lower[i..end]));
        }
    }
    lower
        .split(|c: char| !c.is_ascii_alphanumeric())
        .find(|token| matches!(*token, "v0" | "v1" | "v2" | "v3"))
        .map(str::to_uppercase)
}
fn year_of(groups: &[&str]) -> Option<String> {
    groups
        .iter()
        .flat_map(|g| g.split(|c: char| !c.is_ascii_alphanumeric()))
        .find_map(|token| {
            let year = token.parse::<u16>().ok()?;
            (token.len() == 4 && (1900..=2099).contains(&year)).then(|| token.to_owned())
        })
}
fn is_meta_group(group: &str) -> bool {
    let lower = group.to_lowercase();
    let has_year = group
        .split(|c: char| !c.is_ascii_alphanumeric())
        .any(|token| {
            token.len() == 4
                && token
                    .parse::<u16>()
                    .is_ok_and(|year| (1900..=2099).contains(&year))
        });
    has_year
        || format_of(group).is_some()
        || quality_of(group).is_some()
        || lower.contains("tracks")
        || lower.contains(".cue")
        || lower.contains("image")
}
fn strip_leading_groups(mut text: &str) -> &str {
    loop {
        let trimmed = text.trim_start();
        let Some(open) = trimmed.chars().next() else {
            break;
        };
        let close = match open {
            '(' => ')',
            '[' => ']',
            _ => break,
        };
        let Some(pos) = trimmed.find(close) else {
            break;
        };
        text = &trimmed[pos + 1..];
    }
    text.trim()
}
fn year_tail(text: &str) -> Option<(usize, String)> {
    let bytes = text.as_bytes();
    let mut last = None;
    let mut i = 0;
    while i + 4 <= bytes.len() {
        let bounded = bytes[i].is_ascii_digit()
            && bytes[i..i + 4].iter().all(u8::is_ascii_digit)
            && (i == 0 || !bytes[i - 1].is_ascii_digit())
            && (i + 4 == bytes.len() || !bytes[i + 4].is_ascii_digit());
        if bounded {
            if text[i..i + 4]
                .parse::<u16>()
                .is_ok_and(|year| (1900..=2099).contains(&year))
            {
                last = Some((i, i + 4));
            }
            i += 4;
        } else {
            i += 1;
        }
    }
    let (start, end) = last?;
    let mut range_start = start;
    if start >= 5 && bytes[start - 1] == b'-' {
        let prev = start - 5;
        if (prev == 0 || !bytes[prev - 1].is_ascii_digit())
            && text[prev..start - 1]
                .parse::<u16>()
                .is_ok_and(|year| (1900..=2099).contains(&year))
        {
            range_start = prev;
        }
    }
    Some((range_start, text[range_start..end].to_owned()))
}
fn strip_trailing_groups(mut text: &str) -> &str {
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
        if !is_meta_group(&trimmed[pos + 1..trimmed.len() - 1]) {
            break;
        }
        text = trimmed[..pos].trim_end();
    }
    text
}
fn parse_title_fields(title: &str) -> Fields {
    let normalized = title.replace(['–', '—', '−'], "-");
    let groups = bracket_groups(&normalized);
    let mut year = year_of(&groups);
    let format = groups
        .iter()
        .find_map(|group| format_of(group))
        .or_else(|| format_of(&normalized));
    let quality = groups
        .iter()
        .find_map(|group| quality_of(group))
        .or_else(|| quality_of(&normalized));
    let (artist, album) = if let Some((artist, rest)) = normalized.split_once(" - ") {
        let stripped = strip_trailing_groups(rest);
        let album = if let Some((pos, found)) = year_tail(stripped) {
            year.get_or_insert(found);
            nonempty(stripped[..pos].trim_end_matches(['(', '[', '-', ',', ' ']))
        } else {
            nonempty(stripped)
        };
        (nonempty(strip_leading_groups(artist)), album)
    } else {
        (None, None)
    };
    Fields {
        artist,
        album,
        year,
        format,
        quality,
    }
}
fn element_lines(html: &str) -> Vec<String> {
    let fragment = Html::parse_fragment(html);
    let mut raw = String::new();
    for node in fragment.tree.root().descendants() {
        match node.value() {
            Node::Text(text) => raw.push_str(text),
            Node::Element(element) => {
                let name = element.name();
                let post_br = name == "span"
                    && element
                        .attr("class")
                        .is_some_and(|classes| classes.split_whitespace().any(|c| c == "post-br"));
                if name == "br"
                    || post_br
                    || matches!(
                        name,
                        "div"
                            | "p"
                            | "li"
                            | "tr"
                            | "h1"
                            | "h2"
                            | "h3"
                            | "h4"
                            | "h5"
                            | "ul"
                            | "ol"
                            | "table"
                            | "hr"
                            | "blockquote"
                    )
                {
                    raw.push('\n');
                } else if matches!(name, "td" | "th") {
                    raw.push(' ');
                }
            }
            _ => {}
        }
    }
    raw.lines()
        .map(|line| line.split_whitespace().collect::<Vec<_>>().join(" "))
        .filter(|line| !line.is_empty())
        .collect()
}
fn is_tracklist_heading(line: &str) -> bool {
    let lower = line.to_lowercase();
    let head = lower.split(':').next().unwrap_or("").trim();
    matches!(
        head,
        "треклист"
            | "tracklist"
            | "список композиций"
            | "список треков"
            | "содержание"
            | "треки"
    ) || (head == "альбомы"
        && lower
            .split_once(':')
            .is_none_or(|(_, v)| v.trim().is_empty()))
}
fn is_album_heading(line: &str) -> bool {
    let text = line.trim_start();
    let digits = text.bytes().take_while(u8::is_ascii_digit).count();
    digits == 4 && text[digits..].starts_with(" - ")
}
fn is_disc_heading(line: &str) -> bool {
    let lower = line.trim().to_lowercase();
    (lower.starts_with("cd ") || lower.starts_with("disc ") || lower.starts_with("диск "))
        && lower.len() < 40
}
fn is_group_heading(line: &str) -> bool {
    let lower = line.trim().to_lowercase();
    let head = lower.trim_end_matches(':').trim();
    head.starts_with("ep")
        || head == "прочее"
        || head == "синглы"
        || head == "альбомы"
        || head == "сборники"
        || head == "мини-альбомы"
        || head == "ремиксы"
        || head == "бонусы"
}
fn is_track_line(line: &str) -> bool {
    let text = line.trim_start();
    let digits = text.bytes().take_while(u8::is_ascii_digit).count();
    if digits == 0 || digits > 3 {
        return false;
    }
    let rest = &text[digits..];
    if let Some(after) = rest.strip_prefix('.').or_else(|| rest.strip_prefix(')')) {
        return after.is_empty()
            || after.starts_with(' ')
            || after.starts_with('\t')
            || after.chars().next().is_some_and(|c| !c.is_ascii_digit());
    }
    rest.starts_with(" - ") || rest.starts_with('-') && rest.len() > 1
}
fn is_section_heading(line: &str) -> bool {
    if is_track_line(line) || is_disc_heading(line) {
        return false;
    }
    let lower = line.to_lowercase();
    let head = lower.split(':').next().unwrap_or("").trim();
    matches!(
        head,
        "скриншоты"
            | "доп. информация"
            | "дополнительная информация"
            | "примечание"
            | "примечания"
            | "пароль"
            | "релиз группы"
            | "дополнительно"
    )
}
fn parse_description(html: &str) -> Description {
    let lines = element_lines(html);
    let mut description = Description::default();
    let mut track_index = None;
    for (i, line) in lines.iter().enumerate() {
        if track_index.is_none() && is_tracklist_heading(line) {
            track_index = Some(i);
        }
        let Some((label, value)) = line.split_once(':') else {
            continue;
        };
        let Some(value) = nonempty(value) else {
            continue;
        };
        let key = label.trim().to_lowercase();
        match key.as_str() {
            "исполнитель" | "исполнители" | "артист" | "artist" => {
                description.fields.artist.get_or_insert(value);
            }
            "альбом" | "название альбома" | "album" | "релиз" => {
                description.fields.album.get_or_insert(value);
            }
            "год выпуска" | "год издания" | "год" | "дата релиза" | "дата выхода" | "year" =>
            {
                description.fields.year.get_or_insert(value);
            }
            "жанр" | "жанры" | "стиль" | "genre" => {
                description.genre.get_or_insert(value);
            }
            "страна" | "страна исполнителя (группы)" | "страна производитель" | "country" =>
            {
                description.country.get_or_insert(value);
            }
            "формат" | "аудиокодек" | "аудио" | "format" => {
                description.fields.format.get_or_insert(value);
            }
            "тип рипа" => {
                description.rip.get_or_insert(value);
            }
            "качество" | "битрейт" | "битрейт аудио" | "аудио битрейт" | "quality" =>
            {
                description.fields.quality.get_or_insert(value);
            }
            "продолжительность" | "время звучания" | "duration" => {
                description.duration.get_or_insert(value);
            }
            "издатель" | "лейбл" | "издатель (лейбл)" | "label" | "record label" =>
            {
                description.label.get_or_insert(value);
            }
            _ => {}
        }
    }
    if let Some(rip) = description.rip.take() {
        let format = description.fields.format.take();
        description.fields.format = match format {
            Some(format) if format.to_lowercase().contains(&rip.to_lowercase()) => Some(format),
            Some(format) => Some(format!("{format} ({rip})")),
            None => Some(rip),
        };
    }
    let start = track_index.map_or(0, |i| i + 1);
    for line in &lines[start..] {
        if track_index.is_some() && is_section_heading(line) {
            break;
        }
        let album_heading = track_index.is_some() && is_album_heading(line);
        if album_heading
            && description.tracks.last().is_some_and(|previous| {
                is_album_heading(previous)
                    && previous.split(" (").next().map(str::trim)
                        == line.split(" (").next().map(str::trim)
            })
        {
            continue;
        }
        if is_track_line(line)
            || album_heading
            || (track_index.is_some() && (is_disc_heading(line) || is_group_heading(line)))
        {
            description.tracks.push(line.clone());
        }
    }
    description
}
fn parse_topics(html: &str) -> Vec<Topic> {
    let doc = Html::parse_document(html);
    let selector = Selector::parse("a.tLink, a.torTopic").unwrap();
    let size_selector = Selector::parse("td.tor-size").unwrap();
    let seed_selector = Selector::parse(".seedmed, .seed, .seedbold").unwrap();
    let peer_selector = Selector::parse(".leechmed, .leech").unwrap();
    doc.select(&selector)
        .filter_map(|a| {
            let id = a
                .value()
                .attr("href")?
                .split("t=")
                .nth(1)?
                .split('&')
                .next()?
                .parse::<u64>()
                .ok()?;
            let title = a.text().collect::<String>().trim().to_owned();
            let row = a
                .ancestors()
                .filter_map(scraper::ElementRef::wrap)
                .find(|e| e.value().name() == "tr");
            let cell = |selector: &Selector| {
                row.and_then(|r| r.select(selector).next())
                    .map(|e| e.text().collect::<String>().trim().to_owned())
                    .filter(|s| !s.is_empty())
            };
            let number = |selector: &Selector| {
                cell(selector).and_then(|s| s.replace([' ', '\u{a0}'], "").parse().ok())
            };
            let fields = parse_title_fields(&title);
            Some(Topic {
                id,
                title,
                url: format!("https://rutracker.org/forum/viewtopic.php?t={id}"),
                size: cell(&size_selector),
                seeds: number(&seed_selector),
                peers: number(&peer_selector),
                artist: fields.artist,
                album: fields.album,
                year: fields.year,
                format: fields.format,
                quality: fields.quality,
            })
        })
        .collect()
}
fn parse_topic(html: &str, id: u64) -> TopicDetails {
    let doc = Html::parse_document(html);
    let title_selector = Selector::parse("#topic-title, h1.maintitle").unwrap();
    let title = doc
        .select(&title_selector)
        .next()
        .map(|e| {
            e.text()
                .collect::<String>()
                .split_whitespace()
                .collect::<Vec<_>>()
                .join(" ")
        })
        .unwrap_or_default();
    let title_fields = parse_title_fields(&title);
    let post_selector = Selector::parse(".post_body").unwrap();
    let description = doc
        .select(&post_selector)
        .next()
        .map(|post| parse_description(&post.inner_html()))
        .unwrap_or_default();
    let magnet_selector = Selector::parse("a.magnet-link").unwrap();
    let magnet = doc.select(&magnet_selector).find_map(|a| {
        a.value()
            .attr("href")
            .filter(|href| href.starts_with("magnet:?"))
            .map(str::to_owned)
    });
    TopicDetails {
        id,
        url: format!("https://rutracker.org/forum/viewtopic.php?t={id}"),
        title,
        artist: description.fields.artist.or(title_fields.artist),
        album: description.fields.album.or(title_fields.album),
        year: description.fields.year.or(title_fields.year),
        genre: description.genre,
        country: description.country,
        duration: description.duration,
        label: description.label,
        format: description.fields.format.or(title_fields.format),
        quality: description.fields.quality.or(title_fields.quality),
        tracks: description.tracks,
        magnet,
    }
}
impl TrackerProvider for RuTracker {
    fn torrents<'a>(&'a self, q: &'a str) -> Search<'a, Topic> {
        Box::pin(async move {
            let encoded = encode(q);
            let url = format!("https://rutracker.org/forum/tracker.php?nm={encoded}");
            Ok(parse_topics(&self.fetch_html(&url).await?))
        })
    }
    fn topic<'a>(&'a self, id: u64) -> Lookup<'a, TopicDetails> {
        Box::pin(async move {
            let url = format!("https://rutracker.org/forum/viewtopic.php?t={id}");
            Ok(parse_topic(&self.fetch_html(&url).await?, id))
        })
    }
}
#[test]
fn uses_fresh_clearance_and_preserves_session() {
    assert_eq!(
        merge_clearance("bb_session=abc; cf_clearance=old; bb_t=a=b", "new"),
        "bb_session=abc; bb_t=a=b; cf_clearance=new"
    );
}
#[test]
fn topic_id_only() {
    assert_eq!(
        parse_topics(r#"<a class="tLink" href="viewtopic.php?t=42">Demo</a>"#)[0].url,
        "https://rutracker.org/forum/viewtopic.php?t=42"
    );
}
#[test]
fn search_row_metadata() {
    let t = parse_topics(
        r#"<table><tr><td><a class="tLink" href="viewtopic.php?t=42">Artist - Album (2020) [FLAC|Lossless]</a></td><td class="tor-size">1.2 GB</td><td><b class="seedmed">12</b></td><td class="leechmed">3</td></tr></table>"#,
    );
    assert_eq!(t[0].id, 42);
    assert_eq!(t[0].size.as_deref(), Some("1.2 GB"));
    assert_eq!(t[0].seeds, Some(12));
    assert_eq!(t[0].peers, Some(3));
    assert_eq!(t[0].artist.as_deref(), Some("Artist"));
    assert_eq!(t[0].album.as_deref(), Some("Album"));
    assert_eq!(t[0].year.as_deref(), Some("2020"));
    assert_eq!(t[0].format.as_deref(), Some("FLAC"));
    assert_eq!(t[0].quality.as_deref(), Some("Lossless"));
}
#[test]
fn title_fields_from_title() {
    let f = parse_title_fields("Artist - Album (2021) [MP3|320 Kbps]");
    assert_eq!(f.artist.as_deref(), Some("Artist"));
    assert_eq!(f.album.as_deref(), Some("Album"));
    assert_eq!(f.year.as_deref(), Some("2021"));
    assert_eq!(f.format.as_deref(), Some("MP3"));
    assert_eq!(f.quality.as_deref(), Some("320 kbps"));
    let f = parse_title_fields("Artist - Album (Deluxe Edition) (2019) [FLAC (tracks+.cue)]");
    assert_eq!(f.album.as_deref(), Some("Album (Deluxe Edition)"));
    assert_eq!(f.format.as_deref(), Some("FLAC"));
}
#[test]
fn title_fields_with_prefixes_and_ranges() {
    let f = parse_title_fields(
        "(Pop) [WEB] Нексюша - Коллекция (4 релиза) - 2020-2026, FLAC (tracks), lossless",
    );
    assert_eq!(f.artist.as_deref(), Some("Нексюша"));
    assert_eq!(f.album.as_deref(), Some("Коллекция (4 релиза)"));
    assert_eq!(f.year.as_deref(), Some("2020-2026"));
    assert_eq!(f.format.as_deref(), Some("FLAC"));
    assert_eq!(f.quality.as_deref(), Some("Lossless"));
    let f = parse_title_fields("[TR24][OF][LDR] Нексюша - Коллекция (9 релизов) - 2020-2026 (Pop)");
    assert_eq!(f.artist.as_deref(), Some("Нексюша"));
    assert_eq!(f.album.as_deref(), Some("Коллекция (9 релизов)"));
    assert_eq!(f.year.as_deref(), Some("2020-2026"));
}
#[test]
fn rutracker_description_labels_and_albums() {
    let details = parse_topic(
        r#"<a id="topic-title">Нексюша - Дискография 2020-2026</a>
        <div class="post_body">
          <span class="post-b">Жанр</span>: Pop<br>
          <span class="post-b">Страна исполнителя (группы)</span>: Russia<br>
          <span class="post-b">Год издания</span>: 2020-2026<br>
          <span class="post-b">Аудиокодек</span>: MP3<br>
          <span class="post-b">Тип рипа</span>: tracks<br>
          <span class="post-b">Битрейт аудио</span>: 112-320 kbps<br>
          <div class="sp-head folded"><span>Альбомы</span></div>
          <div class="sp-head folded"><span>2020 - Time To Suicide (14:08)</span></div>
          <span>01.</span> Жизнь - ситком <span>(1:39)</span><br>
          <span>02.</span> Suicidal <span>(2:24)</span><br>
        </div>"#,
        8,
    );
    assert_eq!(details.genre.as_deref(), Some("Pop"));
    assert_eq!(details.country.as_deref(), Some("Russia"));
    assert_eq!(details.year.as_deref(), Some("2020-2026"));
    assert_eq!(details.format.as_deref(), Some("MP3 (tracks)"));
    assert_eq!(details.quality.as_deref(), Some("112-320 kbps"));
    assert_eq!(
        details.tracks,
        vec![
            "2020 - Time To Suicide (14:08)",
            "01. Жизнь - ситком (1:39)",
            "02. Suicidal (2:24)"
        ]
    );
}
#[test]
fn topic_details_and_tracklist() {
    let details = parse_topic(
        r#"<a id="topic-title">Artist - Album (2020) [FLAC|Lossless]</a>
        <div class="post_body">
          <span class="post-b">Страна:</span> Germany<br>
          <span class="post-b">Жанр:</span> Rock<br>
          <span class="post-b">Год выпуска:</span> 2020<br>
          <span class="post-b">Формат:</span> FLAC (tracks)<br>
          <span class="post-b">Качество:</span> Lossless<br>
          <span class="post-b">Продолжительность:</span> 00:42:10<br>
          <span class="post-b">Треклист:</span><br>
          01. First track (3:20)<br>
          02. Second track (4:01)<br>
          <span class="post-b">Скриншоты:</span><br>
          03. Not a track
        </div>
        <table class="attach"><tr><td><a class="magnet-link" href="magnet:?xt=urn:btih:AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA">magnet</a></td></tr></table>"#,
        7,
    );
    assert_eq!(details.title, "Artist - Album (2020) [FLAC|Lossless]");
    assert_eq!(details.artist.as_deref(), Some("Artist"));
    assert_eq!(details.album.as_deref(), Some("Album"));
    assert_eq!(details.year.as_deref(), Some("2020"));
    assert_eq!(details.genre.as_deref(), Some("Rock"));
    assert_eq!(details.country.as_deref(), Some("Germany"));
    assert_eq!(details.duration.as_deref(), Some("00:42:10"));
    assert_eq!(details.format.as_deref(), Some("FLAC (tracks)"));
    assert_eq!(details.quality.as_deref(), Some("Lossless"));
    assert_eq!(
        details.tracks,
        vec!["01. First track (3:20)", "02. Second track (4:01)"]
    );
    assert_eq!(
        details.magnet.as_deref(),
        Some("magnet:?xt=urn:btih:AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA")
    );
}
#[test]
fn topic_without_description_or_magnet() {
    let details = parse_topic(
        r#"<h1 class="maintitle">Artist - Album [2022, MP3]</h1>"#,
        9,
    );
    assert_eq!(details.artist.as_deref(), Some("Artist"));
    assert_eq!(details.album.as_deref(), Some("Album"));
    assert_eq!(details.year.as_deref(), Some("2022"));
    assert_eq!(details.format.as_deref(), Some("MP3"));
    assert!(details.tracks.is_empty());
    assert!(details.magnet.is_none());
}
