use super::*;
use rand::seq::SliceRandom;
use std::collections::{HashMap, HashSet};
#[derive(Clone, Copy, PartialEq, Default)]
pub enum Tab {
    #[default]
    Tracks,
    Albums,
    Artists,
    Lists,
    Liked,
    Queue,
    Downloads,
}
impl Tab {
    pub const LIBRARY: [Tab; 6] = [
        Self::Tracks,
        Self::Albums,
        Self::Artists,
        Self::Lists,
        Self::Liked,
        Self::Downloads,
    ];
    pub fn name(self) -> &'static str {
        match self {
            Self::Tracks => "Треки",
            Self::Albums => "Альбомы",
            Self::Artists => "Исполнители",
            Self::Lists => "Плейлисты",
            Self::Liked => "Любимые",
            Self::Queue => "Очередь",
            Self::Downloads => "Офлайн",
        }
    }
    pub fn grouped(self) -> bool {
        matches!(self, Self::Albums | Self::Artists | Self::Lists)
    }
}
#[derive(Default, Clone, Copy, PartialEq)]
pub enum Sort {
    #[default]
    Default,
    Artist,
    Title,
    Year,
    Count,
    Recent,
}

impl Tab {
    pub fn sorts(self) -> &'static [(Sort, &'static str)] {
        match self {
            Self::Artists => &[
                (Sort::Default, "По имени"),
                (Sort::Count, "По числу треков"),
            ],
            Self::Albums => &[
                (Sort::Default, "По названию"),
                (Sort::Artist, "По исполнителю"),
                (Sort::Year, "По году выпуска"),
            ],
            Self::Tracks => &[
                (Sort::Default, "По альбому"),
                (Sort::Title, "По названию"),
                (Sort::Recent, "Сначала новые"),
                (Sort::Artist, "По исполнителю"),
            ],
            _ => &[],
        }
    }
}

pub fn track_count(n: usize) -> String {
    let suffix = match (n % 100, n % 10) {
        (11..=14, _) => "ов",
        (_, 1) => "",
        (_, 2..=4) => "а",
        _ => "ов",
    };
    format!("{n} трек{suffix}")
}

pub struct Group {
    pub title: String,
    pub sub: String,
    pub tracks: Vec<usize>,
    pub key: String,
    aliases: Vec<String>,
}
#[derive(Default)]
pub struct Library {
    pub lyrics: Vec<listening::LyricLine>,
    pub report_loading: bool,
    pub tab: Tab,
    pub sort: Sort,
    pub as_list: bool,
    pub multi_disc: bool,
    pub detail: Option<String>,
    pub groups: Vec<Group>,
    pub releases: Vec<Group>,
    pub song_page: usize,
    pub release_pages: [usize; 2],
    pub all_songs: bool,
    pub card: api::ArtistCard,
    pub avatar: Option<std::sync::Arc<Image>>,
    pub related: Vec<(String, String)>,
    pub parent_artist: Option<(String, usize)>,
    pub portrait: Option<usize>,
    pub summary: String,
    pub catalog_status: &'static str,
    pub catalog_request: usize,
    pub heading: String,
    pub queue: Vec<usize>,
    pub cursor: usize,
    pub repeat: u8,
    pub slots: Vec<usize>,
    pub pending: HashSet<String>,
    pub saving: bool,
    pub batch: std::collections::VecDeque<usize>,
    pub pin_pending: HashSet<usize>,
    pub failed: usize,
    pub downloading: HashSet<usize>,
    pub radio: Option<usize>,
    pub mixing: bool,
    pub previous_quick_skip: bool,
    pub skipped: Vec<String>,
    pub protected_until: usize,
    pub listened: f64,
    pub heard: bool,
    pub picks: HashMap<usize, sideb_recommendations::Pick>,
    pub radio_revision: usize,
    pub mesh_radio: bool,
    pub discovery: Option<u8>,
    #[cfg(feature = "smoke")]
    pub advances: usize,
    pub attempted: Option<usize>,
    pub wave: Vec<u8>,
    pub thumbs: HashMap<String, Option<std::sync::Arc<Image>>>,
    pub loading: HashSet<String>,
    recent: std::collections::VecDeque<String>,
    pub cover: Option<std::sync::Arc<Image>>,
    pub generation: usize,
}
fn thumbnail(bytes: Vec<u8>, edge: u32) -> Option<std::sync::Arc<Image>> {
    unsafe extern "C" {
        fn sb_thumbnail(
            input: *const u8,
            len: usize,
            edge: usize,
            output: *mut u8,
            capacity: usize,
        ) -> usize;
    }
    let edge = edge as usize;
    let mut out = vec![0; edge * edge * 8 + 65536];
    // Both buffers stay live for the synchronous call. Swift checks capacity before copying.
    let n = unsafe {
        sb_thumbnail(
            bytes.as_ptr(),
            bytes.len(),
            edge,
            out.as_mut_ptr(),
            out.len(),
        )
    };
    if n == 0 || n > out.len() {
        return None;
    }
    out.truncate(n);
    out.shrink_to_fit();
    Some(std::sync::Arc::new(Image::from_bytes(
        ImageFormat::Png,
        out,
    )))
}

fn number(s: &Option<String>) -> u32 {
    s.as_deref()
        .unwrap_or("")
        .split('/')
        .next()
        .unwrap_or("")
        .parse()
        .unwrap_or(u32::MAX)
}
pub fn track_label(t: &api::Track, slot: usize, multi_disc: bool) -> String {
    let n = number(&t.track);
    let n = if n == u32::MAX { slot + 1 } else { n as usize };
    let disc = number(&t.disc);
    if multi_disc && disc != u32::MAX {
        format!("{disc}·{n}")
    } else {
        n.to_string()
    }
}

#[::core::prelude::v1::test]
fn compilation_uses_server_edition_and_disc_numbers() {
    let t: api::Track = serde_json::from_str(r#"{"id":"a","album":"Mix","title":"A","artist":"Guest","format":"flac","duration":12,
        "groupArtist":"Various","albumKey":"mix","disc":"2/3","track":"10/12","artists":[{"name":"Guest","key":"id:1"}]}"#).unwrap();
    assert_eq!(t.album_key(), "mix");
    assert_eq!(t.owner(), "Various");
    assert_eq!(t.credits()[0].0, "id:1");
    assert_eq!(track_label(&t, 0, true), "2·10");
    assert_eq!(track_count(112), "112 треков");
    assert_eq!(track_count(21), "21 трек");
}

fn matches_track(t: &api::Track, query: &str) -> bool {
    [&t.title, &t.artist, &t.album]
        .iter()
        .any(|v| v.to_lowercase().contains(query))
}

pub(super) fn normalized(value: &str) -> String {
    value
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .to_lowercase()
        .replace('ё', "е")
}
fn year(t: &api::Track) -> Option<&str> {
    t.date.as_deref()?.get(..4)
}
fn same_version(a: &api::Track, b: &api::Track) -> bool {
    normalized(&a.artist) == normalized(&b.artist)
        && normalized(&a.album) == normalized(&b.album)
        && year(a).zip(year(b)).is_none_or(|(x, y)| x == y)
        && [(&a.track, &b.track), (&a.disc, &b.disc)]
            .iter()
            .all(|(x, y)| {
                let (x, y) = (number(x), number(y));
                x == u32::MAX || y == u32::MAX || x == y
            })
        && (a.duration <= 0. || b.duration <= 0. || (a.duration - b.duration).abs() <= 3.)
}

// Match a network name to a local ID only when there is one plausible edition.
fn merge_catalog(groups: &mut Vec<Group>, tracks: &[api::Track], tab: Tab) {
    if !groups
        .iter()
        .any(|g| tracks[g.tracks[0]].mesh_version.is_some())
    {
        return;
    }
    let mut local = HashMap::<_, Vec<usize>>::new();
    let mut remote = Vec::new();
    let mut mixed = Vec::new();
    for g in groups.drain(..) {
        let key = (normalized(&g.title), normalized(&g.sub));
        if tracks[g.tracks[0]].mesh_version.is_some() {
            remote.push((key, g));
        } else {
            local.entry(key).or_default().push(mixed.len());
            mixed.push(g);
        }
    }
    for (key, mut g) in remote {
        let date = year(&tracks[g.tracks[0]]);
        let mut matches = local.get(&key).into_iter().flatten().copied().filter(|&i| {
            tab == Tab::Artists
                || year(&tracks[mixed[i].tracks[0]])
                    .zip(date)
                    .is_none_or(|(a, b)| a == b)
        });
        let index = match (matches.next(), matches.next()) {
            (Some(i), None) => {
                mixed[i].aliases.push(g.key);
                i
            }
            _ => {
                let i = mixed.len();
                mixed.push(Group {
                    tracks: vec![],
                    ..g
                });
                i
            }
        };
        let songs = &mut mixed[index].tracks;
        let mut titles = HashMap::<_, Vec<usize>>::new();
        for &i in songs.iter() {
            titles
                .entry(normalized(&tracks[i].title))
                .or_default()
                .push(i);
        }
        for i in g.tracks.drain(..) {
            let peers = titles.entry(normalized(&tracks[i].title)).or_default();
            if !peers.iter().any(|&j| same_version(&tracks[i], &tracks[j])) {
                peers.push(i);
                songs.push(i);
            }
        }
    }
    *groups = mixed;
}

pub(super) fn groups(s: &Session, tab: Tab, mesh: bool) -> Vec<Group> {
    if tab == Tab::Lists {
        return s
            .playlists
            .iter()
            .map(|l| Group {
                title: l.name.clone(),
                sub: String::new(),
                key: l.id.to_string(),
                aliases: vec![],
                tracks: l.resolve(s),
            })
            .collect();
    }
    let mut result = HashMap::new();
    for (i, t) in s.tracks.iter().enumerate() {
        if t.mesh_version.is_some() && !mesh {
            continue;
        }
        let mut add = |key: String, title: &str, sub: &str| {
            result
                .entry(key.clone())
                .or_insert_with(|| Group {
                    title: if title.is_empty() {
                        "Без названия".into()
                    } else {
                        title.into()
                    },
                    sub: sub.into(),
                    tracks: vec![],
                    aliases: vec![],
                    key,
                })
                .tracks
                .push(i);
        };
        if tab == Tab::Artists {
            for (key, name) in t.credits() {
                add(key, name, "")
            }
        } else {
            add(t.album_key(), &t.album, t.owner())
        }
    }
    let mut v: Vec<_> = result.into_values().collect();
    if mesh {
        merge_catalog(&mut v, &s.tracks, tab);
    }
    v.sort_by_cached_key(|g| (g.title.to_lowercase(), g.sub.to_lowercase(), g.key.clone()));
    if tab == Tab::Albums {
        for g in &mut v {
            g.tracks.sort_by_key(|i| {
                let t = &s.tracks[*i];
                (number(&t.disc), number(&t.track))
            })
        }
    }
    v
}
impl Group {
    pub fn caption(&self, s: &Session) -> String {
        if self.sub.is_empty() {
            return track_count(self.tracks.len());
        }
        let year = s.tracks[self.tracks[0]]
            .date
            .as_deref()
            .and_then(|d| d.get(..4));
        match year {
            Some(year) => format!("{} · {year}", self.sub),
            None => self.sub.clone(),
        }
    }
    pub fn artwork(&self, s: &Session) -> Option<usize> {
        self.tracks
            .iter()
            .copied()
            .find(|&i| s.tracks[i].cover == Some(true))
    }
}
impl Desktop {
    pub fn back(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if let Some((artist, page)) = self.lib.parent_artist.take() {
            self.navigate(Tab::Artists, Some(artist), w, cx);
            self.lib.song_page = page.min(self.visible.len().saturating_sub(1) / 5);
        } else {
            self.navigate(self.lib.tab, None, w, cx);
        }
    }
    pub fn navigate(
        &mut self,
        tab: Tab,
        detail: Option<String>,
        win: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.leave_management(win, cx);
        // A peer may have come back since the previous visit.
        self.lib.thumbs.retain(|_, image| image.is_some());
        self.lib
            .recent
            .retain(|key| self.lib.thumbs.contains_key(key));
        self.lib.parent_artist =
            if self.lib.tab == Tab::Artists && tab == Tab::Albums && detail.is_some() {
                self.lib
                    .detail
                    .clone()
                    .map(|artist| (artist, self.lib.song_page))
            } else {
                None
            };
        self.lib.song_page = 0;
        self.lib.release_pages = [0; 2];
        self.lib.all_songs = false;
        self.lib.card = api::ArtistCard::default();
        self.lib.avatar = None;
        self.lib.related.clear();
        if self.lib.tab != tab {
            self.lib.sort = Sort::Default;
        }
        self.lib.tab = tab;
        self.lib.detail = detail;
        self.lib.catalog_request += 1;
        self.lib.catalog_status = "";
        self.search
            .update(cx, |field, cx| field.set_value("", win, cx));
        self.filter(cx);
        if matches!(tab, Tab::Artists | Tab::Albums) && self.lib.detail.is_some() {
            self.load_catalog(cx);
        }
        if matches!(tab, Tab::Lists | Tab::Queue) {
            let name = if self.lib.detail.is_some() {
                self.lib.heading.clone()
            } else {
                String::new()
            };
            self.list_name
                .update(cx, |field, cx| field.set_value(name, win, cx));
        }
    }
    fn load_catalog(&mut self, cx: &mut Context<Self>) {
        let Some(s) = &self.session else { return };
        let Some(&first) = self.visible.first() else {
            return;
        };
        if s.offline {
            return;
        }
        let t = &s.tracks[first];
        if self.lib.tab == Tab::Artists
            && let Some(key) = self.lib.detail.clone()
        {
            let api = s.api.clone();
            let stamp = (self.epoch, self.lib.catalog_request);
            let task = cx.background_spawn(async move {
                let (card, bytes) = api.artist_card(&key)?;
                Some((card, bytes.and_then(|data| thumbnail(data, 640))))
            });
            cx.spawn(async move |view, cx| {
                let Some((card, avatar)) = task.await else {
                    return;
                };
                _ = view.update(cx, |v, cx| {
                    if stamp == (v.epoch, v.lib.catalog_request) {
                        v.lib.card = card;
                        v.lib.avatar = avatar;
                        v.filter(cx);
                    }
                });
            })
            .detach();
        }
        let (artist, album) = if self.lib.tab == Tab::Artists {
            (self.lib.heading.clone(), String::new())
        } else {
            (t.owner().to_owned(), t.album.clone())
        };
        let text = format!("{artist} {album}");
        let text = text.trim().to_owned();
        if artist.trim().is_empty() || text.chars().filter(|c| c.is_alphanumeric()).count() < 2 {
            return;
        }
        let api = s.api.clone();
        let stamp = (self.epoch, self.lib.catalog_request);
        self.lib.catalog_status = "Ищем в SiftMesh…";
        let task = cx.background_spawn(async move {
            let reply = api.post(
                "siftmesh/community/search",
                &serde_json::json!({"text": text}),
            )?;
            if reply.status().as_u16() == 403 {
                return Ok::<_, reqwest::Error>(None);
            }
            let data = reply.error_for_status()?.json::<serde_json::Value>()?;
            Ok(Some(data))
        });
        cx.spawn(async move |view, cx| {
            let reply = task.await;
            _ = view.update(cx, |v, cx| {
                if stamp != (v.epoch, v.lib.catalog_request) {
                    return;
                }
                v.lib.catalog_status = match reply {
                    Ok(Some(data)) => {
                        let found = Self::catalog_tracks(&data, &artist, &album);
                        if let Some(s) = v.session.as_mut() {
                            s.remember_mesh(found);
                        }
                        if data["partial"] == true {
                            "Выдача SiftMesh может быть неполной"
                        } else {
                            ""
                        }
                    }
                    Ok(None) => "",
                    Err(_) => "Не удалось обновить данные SiftMesh",
                };
                v.filter(cx);
            });
        })
        .detach();
    }
    pub fn browsing(&self) -> bool {
        self.lib.tab.grouped() && self.lib.detail.is_none()
    }
    pub fn filter(&mut self, cx: &mut Context<Self>) {
        let Some(s) = &self.session else { return };
        let q = self.search.read(cx).value().trim().to_lowercase();
        let tab = self.lib.tab;
        self.lib.heading = tab.name().into();
        self.lib.groups.clear();
        self.lib.releases.clear();
        self.lib.summary.clear();
        self.lib.portrait = None;
        self.lib.multi_disc = false;
        self.visible.clear();
        self.lib.slots.clear();
        let mut indices = match tab {
            Tab::Tracks | Tab::Liked => (0..s.tracks.len())
                .filter(|&i| {
                    s.tracks[i].mesh_version.is_none()
                        && (tab == Tab::Tracks || s.liked(&s.tracks[i]))
                })
                .collect(),
            Tab::Queue => self.lib.queue.clone(),
            Tab::Downloads => (0..s.tracks.len())
                .filter(|&i| s.files.contains_key(&s.tracks[i].id))
                .collect(),
            _ => {
                let mesh = self.lib.detail.is_some() && !s.offline;
                let all = groups(s, tab, mesh);
                if let Some(key) = &self.lib.detail {
                    if let Some(g) = all
                        .into_iter()
                        .find(|g| g.key == *key || g.aliases.contains(key))
                    {
                        self.lib.portrait = g.artwork(s);
                        self.lib.heading = g.title;
                        if matches!(tab, Tab::Artists | Tab::Albums) {
                            let seconds =
                                g.tracks.iter().map(|&i| s.tracks[i].duration).sum::<f64>();
                            let meta = if tab == Tab::Artists {
                                let ids: HashSet<_> =
                                    g.tracks.iter().map(|&i| s.tracks[i].album_key()).collect();
                                self.lib.releases = groups(s, Tab::Albums, mesh)
                                    .into_iter()
                                    .filter(|a| {
                                        ids.contains(&a.key)
                                            || a.aliases.iter().any(|k| ids.contains(k))
                                    })
                                    .collect();
                                self.lib.releases.sort_by_cached_key(|a| {
                                    std::cmp::Reverse(
                                        self.lib.card.date(&s.tracks[a.tracks[0]]).to_owned(),
                                    )
                                });
                                format!("Альбомов · {}", self.lib.releases.len())
                            } else {
                                let t = &s.tracks[g.tracks[0]];
                                self.lib.multi_disc =
                                    g.tracks.iter().any(|&i| s.tracks[i].disc != t.disc);
                                [Some(g.sub), t.date.clone(), t.genre.clone()]
                                    .into_iter()
                                    .flatten()
                                    .filter(|v| !v.is_empty())
                                    .collect::<Vec<_>>()
                                    .join("   ·   ")
                            };
                            let count = track_count(g.tracks.len());
                            self.lib.summary =
                                if g.tracks.iter().any(|&i| s.tracks[i].mesh_version.is_some()) {
                                    format!("SiftMesh   ·   {meta}   ·   {count}")
                                } else {
                                    format!(
                                        "{meta}   ·   {count}   ·   {} мин.",
                                        (seconds / 60.).round() as u64
                                    )
                                };
                        }
                        g.tracks
                    } else {
                        vec![]
                    }
                } else {
                    self.lib.groups = all
                        .into_iter()
                        .filter(|g| {
                            q.is_empty()
                                || g.title.to_lowercase().contains(&q)
                                || g.sub.to_lowercase().contains(&q)
                                || g.tracks.iter().any(|&i| matches_track(&s.tracks[i], &q))
                        })
                        .collect();
                    match self.lib.sort {
                        Sort::Count => self
                            .lib
                            .groups
                            .sort_by_key(|g| std::cmp::Reverse(g.tracks.len())),
                        Sort::Year => self.lib.groups.sort_by_cached_key(|g| {
                            std::cmp::Reverse(s.tracks[g.tracks[0]].date.clone())
                        }),
                        Sort::Artist => {
                            self.lib.groups.sort_by_cached_key(|g| g.sub.to_lowercase())
                        }
                        _ => {}
                    }
                    vec![]
                }
            }
        };
        if tab == Tab::Artists
            && let Some(key) = self.lib.detail.as_ref()
        {
            indices.sort_by_cached_key(|&i| self.lib.card.rank(&s.tracks[i]));
            let genres: HashSet<_> = indices
                .iter()
                .filter_map(|&i| s.tracks[i].genre.as_deref())
                .filter(|g| !g.is_empty())
                .collect();
            let mut counts = HashMap::new();
            for track in &s.tracks {
                if !track.genre.as_deref().is_some_and(|g| genres.contains(g)) {
                    continue;
                }
                let credits = track.credits();
                if credits.iter().any(|(id, _)| id == key) {
                    continue;
                }
                for (id, name) in credits {
                    if !name.is_empty() {
                        *counts.entry((id, name)).or_insert(0usize) += 1;
                    }
                }
            }
            let mut people: Vec<_> = counts.into_iter().collect();
            people.sort_by(|(a, x), (b, y)| y.cmp(x).then(a.cmp(b)));
            self.lib.related = people
                .into_iter()
                .take(5)
                .map(|((id, name), _)| (id, name.to_string()))
                .collect();
        }
        if tab == Tab::Tracks && self.lib.sort == Sort::Recent {
            indices.sort_by_key(|&i| std::cmp::Reverse(s.tracks[i].added));
        } else if tab == Tab::Tracks {
            indices.sort_by_cached_key(|&i| {
                let t = &s.tracks[i];
                let key = match self.lib.sort {
                    Sort::Title => &t.title,
                    Sort::Artist => &t.artist,
                    _ => &t.album,
                };
                (
                    key.to_lowercase(),
                    t.album.to_lowercase(),
                    number(&t.disc),
                    number(&t.track),
                )
            });
        }
        for (slot, i) in indices.into_iter().enumerate() {
            let t = &s.tracks[i];
            if q.is_empty() || matches_track(t, &q) {
                self.visible.push(i);
                self.lib.slots.push(slot);
            }
        }
        self.lib.song_page = self
            .lib
            .song_page
            .min(self.visible.len().saturating_sub(1) / 5);
        cx.notify();
    }
    pub fn play_group(&mut self, index: usize, cx: &mut Context<Self>) {
        let Some(g) = self.lib.groups.get(index) else {
            return;
        };
        let Some(&first) = g.tracks.first() else {
            return;
        };
        self.lib.queue = g.tracks.clone();
        self.end_radio();
        self.lib.cursor = 0;
        self.play(first, cx);
    }
    pub fn choose(&mut self, pos: usize, cx: &mut Context<Self>) {
        if self.lib.tab == Tab::Queue {
            self.lib.cursor = self.lib.slots[pos]
        } else {
            self.end_radio();
            self.lib.queue = self.visible.clone();
            self.lib.cursor = pos;
        }
        self.play(self.lib.queue[self.lib.cursor], cx);
    }
    pub fn shuffle(&mut self, cx: &mut Context<Self>) {
        if self.visible.is_empty() {
            return;
        }
        self.lib.queue = self.visible.clone();
        self.end_radio();
        self.lib.queue.shuffle(&mut rand::rng());
        self.lib.cursor = 0;
        self.play(self.lib.queue[0], cx);
        if self.lib.tab == Tab::Queue {
            self.filter(cx)
        }
    }
    pub fn step(&mut self, by: isize, cx: &mut Context<Self>) {
        let skipped = self.current.and_then(|i| {
            let t = &self.session.as_ref()?.tracks[i];
            (by == 1
                && self.lib.radio.is_some()
                && self.lib.listened > 0.
                && self.lib.listened < sideb_recommendations::thresholds(t.duration).skip)
                .then(|| t.key())
        });
        let quick = skipped.is_some();
        if let Some(key) = skipped {
            self.lib.skipped.retain(|k| k != key);
            self.lib.skipped.push(key.to_owned());
            if self.lib.skipped.len() > 5 {
                self.lib.skipped.remove(0);
            }
        }
        let redirect = quick
            && self.lib.radio == Some(0)
            && self.lib.previous_quick_skip
            && self.lib.cursor >= self.lib.protected_until;
        self.lib.previous_quick_skip = false;
        if by == 1 {
            self.feedback("skip", cx);
        }
        if redirect {
            self.redirect_wave(cx);
        } else {
            self.advance(by, cx);
            self.lib.previous_quick_skip = quick;
        }
    }
    pub fn advance(&mut self, by: isize, cx: &mut Context<Self>) {
        if self.current.is_none() && self.lib.queue.is_empty() && self.browsing() {
            self.play_group(0, cx);
            return;
        }
        if self.current.is_none() && self.lib.tab != Tab::Queue && !self.visible.is_empty() {
            self.choose(0, cx);
            return;
        }
        let n = self.lib.queue.len();
        if n == 0 {
            return;
        }
        let pos = if self.current.is_none() {
            0
        } else if self.lib.repeat == 1 {
            (self.lib.cursor as isize + by).rem_euclid(n as isize) as usize
        } else {
            self.lib.cursor.saturating_add_signed(by)
        };
        if pos >= n {
            if by == 1 {
                self.stop();
                cx.notify()
            }
            return;
        }
        self.lib.cursor = pos;
        self.play(self.lib.queue[pos], cx);
        self.backwards = by < 0;
        if let Some(mode) = self.lib.radio
            && n - pos <= 3
        {
            self.radio(mode, true, cx)
        }
    }
    pub fn like(&mut self, i: usize, cx: &mut Context<Self>) {
        let Some(s) = &self.session else { return };
        if s.offline {
            self.message = "Для лайка нужна сеть";
            cx.notify();
            return;
        }
        let t = &s.tracks[i];
        let key = t.key().to_owned();
        let value = !s.liked(t);
        let context = self.lib.picks.get(&i).map(|p| p.context);
        if !self.lib.pending.insert(key.clone()) {
            return;
        }
        let api = s.api.clone();
        let epoch = self.epoch;
        let job = cx.background_spawn(async move {
            let ok = api.like(&key, value, context);
            (key, ok)
        });
        cx.spawn(async move |view, cx| {
            let (key, ok) = job.await;
            _ = view.update(cx, |this, cx| {
                if this.epoch != epoch {
                    return;
                }
                this.lib.pending.remove(&key);
                if ok {
                    let profile = &mut this.session.as_mut().unwrap().profile;
                    if let Some(x) = context
                        && value
                    {
                        profile.model.observe(x, 1.);
                    }
                    if value {
                        this.lib.skipped.retain(|k| k != &key);
                    }
                    profile.taste.entry(key).or_default().liked = value;
                    this.message = "";
                    this.filter(cx)
                } else {
                    this.message = "Не удалось сохранить лайк";
                    cx.notify()
                }
            });
        })
        .detach();
    }
    pub fn load_cover(&mut self, i: usize, row: bool, cx: &mut Context<Self>) {
        let Some(s) = &self.session else { return };
        let Some(track) = s.tracks.get(i) else { return };
        if track.cover == Some(true) {
            self.fetch_cover(
                if row {
                    track.row_key()
                } else {
                    track.cover_key().to_owned()
                },
                track.id.clone(),
                if row { 128 } else { 640 },
                cx,
            );
        }
    }
    pub(super) fn fetch_cover(
        &mut self,
        key: String,
        id: String,
        edge: u32,
        cx: &mut Context<Self>,
    ) {
        let Some(s) = &self.session else { return };
        let current = self.current.is_some_and(|i| s.tracks[i].cover_key() == key);
        if self.lib.thumbs.contains_key(&key)
            || (self.lib.loading.len() >= 3 && !current)
            || !self.lib.loading.insert(key.clone())
        {
            return;
        }
        let api = s.api.clone();
        let epoch = self.epoch;
        let local = s.files.get(&id).cloned();
        let offline = s.offline;
        let job = cx.background_spawn(async move {
            let bytes = local
                .and_then(|path| storage::resource(&path, "cover"))
                .or_else(|| if offline { None } else { api.art(&id, edge) })?;
            thumbnail(bytes, edge)
        });
        cx.spawn(async move |view, cx| {
            let image = job.await;
            _ = view.update(cx, |this, cx| {
                if this.epoch != epoch {
                    return;
                }
                this.lib.loading.remove(&key);
                if this.current.is_some_and(|idx| {
                    this.session.as_ref().unwrap().tracks[idx].cover_key() == key
                }) {
                    this.lib.cover = image.clone();
                    this.prepare_label(cx);
                }
                this.lib.thumbs.insert(key.clone(), image);
                this.lib.recent.push_back(key);
                if this.lib.recent.len() > 64
                    && let Some(old) = this.lib.recent.pop_front()
                {
                    this.lib.thumbs.remove(&old);
                }
                cx.notify()
            });
        })
        .detach();
    }
    pub fn metadata(&mut self, i: usize, cx: &mut Context<Self>) {
        self.lib.lyrics.clear();
        self.cancel_seek();
        self.backwards = false;
        let s = self.session.as_ref().unwrap();
        let id = s.tracks[i].id.clone();
        let api = s.api.clone();
        let local = s.files.get(&id).cloned();
        let offline = s.offline;
        self.lib.cover = self
            .lib
            .thumbs
            .get(s.tracks[i].cover_key())
            .cloned()
            .flatten();
        self.load_cover(i, false, cx);
        self.lib.wave.clear();
        self.lib.previous_quick_skip = false;
        self.lib.generation += 1;
        self.prepare_label(cx);
        self.normalize(cx);
        let stamp = (self.epoch, self.lib.generation);
        let job = cx.background_spawn(async move {
            local
                .and_then(|path| storage::resource(&path, "wave"))
                .unwrap_or_else(|| if offline { vec![] } else { api.wave(&id) })
        });
        cx.spawn(async move |view, cx| {
            let wave = job.await;
            _ = view.update(cx, |this, cx| {
                if stamp == (this.epoch, this.lib.generation) {
                    this.lib.wave = wave;
                    cx.notify()
                }
            });
        })
        .detach();
    }
}
