pub mod participants;
use super::*;
use regex::Regex;
use sideb_sdk::Credit;
use std::{
    collections::{HashMap, HashSet},
    sync::LazyLock,
};

pub(crate) fn key(s: &str) -> String {
    s.split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .to_lowercase()
}
type Rules = HashMap<String, Vec<String>>;

#[derive(serde::Deserialize)]
pub struct Rule {
    label: String,
    names: Vec<String>,
}
pub async fn save(State(s): State<App>, Json(rule): Json<Rule>) -> Result<StatusCode> {
    let label = key(&rule.label);
    let names: Vec<_> = rule.names.iter().map(|n| n.trim()).collect();
    if label.is_empty()
        || label.len() > 4096
        || names.len() > 64
        || names.iter().any(|n| n.is_empty() || n.len() > 4096)
        || names.iter().map(|n| key(n)).collect::<HashSet<_>>().len() != names.len()
    {
        return Ok(StatusCode::BAD_REQUEST);
    }
    let mut tx = s.db.begin().await?;
    if names.is_empty() {
        sqlx::query("DELETE FROM artist_rules WHERE label=?")
            .bind(label)
            .execute(&mut *tx)
            .await?;
    } else {
        sqlx::query("INSERT OR REPLACE INTO artist_rules VALUES(?,?)")
            .bind(label)
            .bind(json!(names).to_string())
            .execute(&mut *tx)
            .await?;
    }
    catalog::credits_changed(&mut tx).await?;
    tx.commit().await?;
    Ok(StatusCode::NO_CONTENT)
}

pub(crate) async fn collection(db: &mut sqlx::SqliteConnection) -> anyhow::Result<Vec<Value>> {
    let rows =
        sqlx::query_scalar::<_, String>("SELECT json_set(metadata,'$.id',id) FROM catalog_files")
            .fetch_all(&mut *db)
            .await?;
    let mut tracks: Vec<Value> = rows
        .iter()
        .map(|raw| serde_json::from_str(raw))
        .collect::<serde_json::Result<_>>()?;
    resolve(db, &mut tracks).await?;
    Ok(tracks)
}

pub async fn resolve(db: &mut sqlx::SqliteConnection, tracks: &mut [Value]) -> anyhow::Result<()> {
    let mut rules = Rules::new();
    for (label, names) in
        sqlx::query_as::<_, (String, String)>("SELECT label,names FROM artist_rules")
            .fetch_all(&mut *db)
            .await?
    {
        rules.insert(label, serde_json::from_str(&names)?);
    }
    participants::resolve(db, tracks, &rules).await?;
    Ok(())
}

static FEAT: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?i)(?:\s*[(\[]\s*|\s+)(?:feat(?:uring)?|ft)\.?\s+").unwrap());
pub fn lead_only(tags: &Value, artist: &str, album_artist: &str) -> bool {
    let Some((lead, others)) = field(tags, "artist").split_once(';') else {
        return false;
    };
    let lead = key(lead);
    !lead.is_empty()
        && others.split(';').any(|name| !name.trim().is_empty())
        && lead == key(artist)
        && lead == key(album_artist)
        && lead == key(field(tags, "albumArtist"))
}

pub fn album_artist(tags: &Value) -> &str {
    let album = field(tags, "albumArtist").trim();
    let raw = if album.is_empty() {
        field(tags, "artist").trim()
    } else {
        album
    };
    let main = FEAT.split(raw).next().unwrap_or(raw).trim();
    let mut parts = main.split(';').map(str::trim).filter(|s| !s.is_empty());
    let Some(first) = parts.next() else {
        return raw;
    };
    if parts.all(|name| key(name) == key(first)) {
        first
    } else {
        main
    }
}

static WEAK: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?i),|\s+(?:&|x|vs\.?|и)\s+").unwrap());
fn credit(name: &str, featured: bool) -> Credit {
    Credit {
        name: name.trim().into(),
        featured,
        id: String::new(),
    }
}
type Known = HashSet<String>;

// Try the longest known prefix first. A comma needs one known side,
// an ampersand or conjunction needs both. Never split inside brackets.
fn parts(s: &str, known: &Known, featured: bool, out: &mut Vec<Credit>, depth: u8) {
    let s = s.trim();
    if s.is_empty() {
        return;
    }
    if depth < 32 && !known.contains(&key(s)) {
        let mut level = 0i32;
        let mut cuts = vec![];
        for (i, c) in s.char_indices() {
            match c {
                '(' | '[' => level += 1,
                ')' | ']' => level -= 1,
                ';' if level == 0 && cuts.len() < 64 => cuts.push(i),
                _ => (),
            }
        }
        if level == 0 {
            let first = cuts.first().copied();
            for i in cuts.into_iter().rev() {
                if known.contains(&key(&s[..i])) || Some(i) == first {
                    parts(&s[..i], known, featured, out, depth + 1);
                    parts(&s[i + 1..], known, featured, out, depth + 1);
                    return;
                }
            }
            let mut best = None;
            for m in WEAK.find_iter(s).take(64) {
                let (a, b) = (s[..m.start()].trim(), s[m.end()..].trim());
                if a.is_empty()
                    || b.is_empty()
                    || a.matches(['(', '[']).count() != a.matches([')', ']']).count()
                {
                    continue;
                }
                let left = known.contains(&key(a));
                let right = known.contains(&key(b));
                if left && (right || m.as_str() == ",")
                    || (best.is_none() && right && m.as_str() == ",")
                {
                    best = Some((a, b))
                }
            }
            if let Some((a, b)) = best {
                parts(a, known, featured, out, depth + 1);
                parts(b, known, featured, out, depth + 1);
                return;
            }
        }
    }
    out.push(credit(s, featured));
}
fn parse(s: &str, known: &Known) -> Vec<Credit> {
    let mut out = vec![];
    if known.contains(&key(s)) {
        return vec![credit(s, false)];
    }
    let mut start = 0;
    let mut close = None;
    for m in FEAT.find_iter(s) {
        let piece = s[start..m.start()].trim();
        let piece = close
            .and_then(|c: char| piece.strip_suffix(c))
            .unwrap_or(piece);
        parts(piece, known, start != 0, &mut out, 0);
        close = if m.as_str().contains('(') {
            Some(')')
        } else if m.as_str().contains('[') {
            Some(']')
        } else {
            None
        };
        start = m.end();
    }
    let tail = s[start..].trim();
    parts(
        close.and_then(|c| tail.strip_suffix(c)).unwrap_or(tail),
        known,
        start != 0,
        &mut out,
        0,
    );
    out
}
fn field<'a>(t: &'a Value, k: &str) -> &'a str {
    t[k].as_str().unwrap_or_default().trim()
}
fn ids(t: &Value) -> Vec<&str> {
    field(t, "artistIds")
        .split([',', ';'])
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .collect()
}
fn structured(t: &Value) -> Vec<Credit> {
    let credits: Vec<Credit> = serde_json::from_value(t["credits"].clone()).unwrap_or_default();
    if !credits.is_empty() {
        return credits;
    }
    if t["tagArtist"] == t["artist"]
        && let Some(names) = t["tagArtists"].as_array()
    {
        return names
            .iter()
            .filter_map(Value::as_str)
            .map(|s| credit(s, false))
            .collect();
    }
    vec![]
}
fn index(tracks: &mut [Value], rules: &Rules) {
    let mut known = Known::new();
    for name in rules.values().flatten() {
        known.insert(key(name));
    }
    for t in tracks.iter() {
        for c in structured(t) {
            known.insert(key(&c.name));
        }
        for k in ["artist", "albumArtist"] {
            let s = field(t, k);
            let id = field(
                t,
                if k == "artist" {
                    "artistIds"
                } else {
                    "albumArtistIds"
                },
            );
            if !s.is_empty()
                && (uuid::Uuid::try_parse(id).is_ok()
                    || (!s.contains(';') && !FEAT.is_match(s) && !WEAK.is_match(s)))
            {
                known.insert(key(s));
            }
        }
    }
    // A name may appear only as a guest. Collect unambiguous components
    // before resolving commas, independently of catalog order.
    let mut guests = Known::new();
    for t in tracks.iter() {
        let raw = field(t, "artist");
        if rules.contains_key(&key(raw)) || !structured(t).is_empty() || known.contains(&key(raw)) {
            continue;
        }
        if raw.contains(';') || FEAT.is_match(raw) {
            for c in parse(raw, &known) {
                if !WEAK.is_match(&c.name) {
                    guests.insert(key(&c.name));
                }
            }
        }
    }
    known.extend(guests);
    // IDs from different catalogs are separate namespaces. Only bridge a name
    // if there is at most one identity per provider.
    let mut aliases: HashMap<String, HashMap<String, HashSet<String>>> = HashMap::new();
    for t in tracks.iter_mut() {
        let raw = field(t, "artist");
        let rule = rules.get(&key(raw));
        let mut cs = structured(t);
        let source = if let Some(names) = rule {
            cs = names.iter().map(|n| credit(n, false)).collect();
            "manual"
        } else if !cs.is_empty() {
            if t["credits"].as_array().is_some_and(|a| !a.is_empty()) {
                "catalog"
            } else {
                "tags"
            }
        } else {
            cs = parse(raw, &known);
            if cs.len() > 1 { "inferred" } else { "original" }
        };
        let ids = ids(t);
        let mut result = vec![];
        for (i, c) in cs.iter().enumerate() {
            if c.name.trim().is_empty() {
                continue;
            }
            // An iTunes display credit may carry only the lead artist's ID.
            let ambiguous_apple = ids.len() == 1
                && ids[0].starts_with("itunes:")
                && WEAK.is_match(raw)
                && !known.contains(&key(raw));
            let id =
                if c.id.is_empty() && ids.len() == cs.len() && rule.is_none() && !ambiguous_apple {
                    ids[i]
                } else {
                    &c.id
                };
            if !id.is_empty() {
                let provider = id.split_once(':').map_or("musicbrainz", |p| p.0);
                aliases
                    .entry(key(&c.name))
                    .or_default()
                    .entry(provider.into())
                    .or_default()
                    .insert(id.into());
            }
            result.push(
                json!({"name":c.name.trim(),"id":id,"role":if c.featured{"featured"}else{"main"}}),
            );
        }
        // Preserve unambiguous provider IDs by name, never by the new
        // position. Adding a guest must not turn a known band into a namesake.
        if let Some(overrides) = t["performerOverride"].as_array() {
            let mut selected = vec![];
            for person in overrides {
                let name = field(person, "name");
                let mut matching = result.iter().filter(|a| key(field(a, "name")) == key(name));
                let id = match (matching.next(), matching.next()) {
                    (Some(a), None) => field(a, "id"),
                    _ => "",
                };
                selected.push(json!({"name":name,"id":id,"role":person["role"]}));
            }
            t["artists"] = Value::Array(selected);
            t["artistSource"] = json!("track");
        } else {
            t["artists"] = Value::Array(result);
            t["artistSource"] = json!(source);
        }
    }
    for t in tracks {
        let mut seen = HashSet::new();
        t["artists"].as_array_mut().unwrap().retain_mut(|c| {
            let name = key(field(c, "name"));
            let mut id = field(c, "id").to_owned();
            if let Some(map) = aliases.get(&name)
                && map.values().all(|ids| ids.len() == 1)
            {
                id = ["musicbrainz", "deezer", "itunes"]
                    .iter()
                    .find_map(|p| map.get(*p)?.iter().next())
                    .cloned()
                    .unwrap_or(id);
            }
            let k = if id.is_empty() {
                format!("name:{name}")
            } else {
                format!("id:{id}")
            };
            c["key"] = json!(k);
            seen.insert(k)
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn names(t: &Value) -> Vec<&str> {
        t["artists"]
            .as_array()
            .unwrap()
            .iter()
            .map(|c| field(c, "name"))
            .collect()
    }
    #[test]
    fn collaborations() {
        let mut tracks = [
            json!({"artist":"Noize MC;White Punk"}),
            json!({"artist":"Дайте танк (!), Рита","albumArtist":"Дайте Танк (!)"}),
            json!({"artist":"АлоэВера (Feat. Электро)"}),
            json!({"artist":"Masha Hima feat Артём"}),
            json!({"artist":"A ft. B"}),
            json!({"artist":"X featuring Y"}),
            json!({"artist":"Justice;King Gizzard & The Lizard Wizard;SZA;Tame Impala"}),
            json!({"artist":"Tyler, The Creator"}),
            json!({"artist":"Earth, Wind & Fire"}),
            json!({"artist":"1.Kla$ & Czar"}),
            json!({"artist":"Czar"}),
            json!({"artist":"1.Kla$"}),
            json!({"artist":"Noize MC, Монеточка"}),
            json!({"artist":"Noize MC"}),
            json!({"artist":"A;a;B"}),
        ];
        index(&mut tracks, &Rules::new());
        assert_eq!(names(&tracks[0]), ["Noize MC", "White Punk"]);
        assert_eq!(names(&tracks[1]), ["Дайте танк (!)", "Рита"]);
        assert_eq!(names(&tracks[2]), ["АлоэВера", "Электро"]);
        for t in &tracks[2..6] {
            assert_eq!(t["artists"][1]["role"], "featured");
        }
        assert_eq!(
            names(&tracks[6]),
            [
                "Justice",
                "King Gizzard & The Lizard Wizard",
                "SZA",
                "Tame Impala"
            ]
        );
        for t in &tracks[7..9] {
            assert_eq!(names(t), [field(t, "artist")]);
        }
        assert_eq!(names(&tracks[9]), ["1.Kla$", "Czar"]);
        assert_eq!(names(&tracks[12]), ["Noize MC", "Монеточка"]);
        assert_eq!(names(&tracks[14]), ["A", "B"]);
    }
    #[test]
    fn overrides_and_ids() {
        let mut tracks = [
            json!({"artist":"A;B"}),
            json!({"artist":"a;b"}),
            json!({"artist":"X, Y"}),
            json!({"artist":"Name","artistIds":"itunes:1"}),
            json!({"artist":"name","artistIds":"deezer:2"}),
            json!({"artist":"NAME"}),
            json!({"artist":"Name;Guest","artistIds":"itunes:1"}),
            json!({"artist":"Group;Two","tagArtist":"Group;Two","tagArtists":["Group;One","Two"]}),
            json!({"artist":"A & B","credits":[{"name":"A","id":"a"},{"name":"B","id":"b","featured":true}]}),
        ];
        index(
            &mut tracks,
            &Rules::from([
                ("a;b".into(), vec!["A;B".into()]),
                ("x, y".into(), vec!["X".into(), "Y".into()]),
            ]),
        );
        assert_eq!(names(&tracks[1]), ["A;B"]);
        assert_eq!(names(&tracks[2]), ["X", "Y"]);
        for t in &tracks[3..7] {
            assert_eq!(t["artists"][0]["key"], "id:deezer:2");
        }
        assert_eq!(tracks[6]["artists"][1]["id"], "");
        assert_eq!(names(&tracks[7]), ["Group;One", "Two"]);
        assert_eq!(tracks[8]["artists"][1]["role"], "featured");
        index(&mut tracks, &Rules::new());
        assert_eq!(names(&tracks[0]), ["A", "B"]);
    }
}
