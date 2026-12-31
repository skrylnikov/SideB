use super::*;
use serde_json::{Value, json};
use std::time::Instant;

#[derive(Clone, Copy, PartialEq)]
pub enum Page {
    Home,
    Operations,
    Search,
    Jobs,
    History,
    Player,
    Metadata,
    General,
    Playback,
    Storage,
    Network,
    Tracker,
    Shares,
}
impl Page {
    const SETTINGS: [Self; 6] = [
        Self::General,
        Self::Playback,
        Self::Storage,
        Self::Network,
        Self::Tracker,
        Self::Shares,
    ];
    pub fn settings(self) -> bool {
        Self::SETTINGS.contains(&self)
    }
    pub fn name(self) -> &'static str {
        match self {
            Self::Home => "Главная",
            Self::Operations => "Операции",
            Self::Search => "Поиск",
            Self::Jobs => "Загрузки",
            Self::History => "История",
            Self::Player => "Проигрыватель",
            Self::Metadata => "Метаданные",
            Self::General => "Основные",
            Self::Playback => "Воспроизведение",
            Self::Storage => "Хранение",
            Self::Network => "Сеть · SiftMesh",
            Self::Tracker => "RuTracker",
            Self::Shares => "Z-Torrent и раздачи",
        }
    }
    fn local(self) -> bool {
        matches!(
            self,
            Self::Home
                | Self::General
                | Self::Playback
                | Self::Storage
                | Self::Player
                | Self::Search
        )
    }
    fn paths(self) -> &'static [&'static str] {
        match self {
            Self::Operations => &["operations", "siftmesh"],
            Self::Metadata => &["enrichment"],
            Self::Tracker => &["settings/rutracker"],
            Self::Home
            | Self::General
            | Self::Playback
            | Self::Storage
            | Self::Player
            | Self::Search => &[],
            Self::Jobs => &["jobs", "siftmesh/saved"],
            Self::Shares => &["jobs/uploads", "siftmesh/albums", "settings/utp"],
            Self::Network => &[
                "siftmesh/community",
                "siftmesh/volunteer",
                "siftmesh/community?map=true",
            ],
            Self::History => &["history?since=0"],
        }
    }
}

const MESH: usize = 0;
const LOCAL: usize = 1;
const ALL: usize = 2;

#[derive(Default)]
struct SearchBatch {
    id: usize,
    query: String,
    all: bool,
    tracks: Vec<usize>,
    groups: Vec<(Tab, library::Group)>,
    artist: Option<library::Group>,
    reply: Option<Result<Value, String>>,
    remote: Option<api::Track>,
}

impl SearchBatch {
    fn mesh_artist(&self) -> Option<api::Track> {
        let reply = self.reply.as_ref()?.as_ref().ok()?;
        if !reply["preview"].is_null() {
            return None;
        }
        let name = library::normalized(&self.query);
        items(&reply["hits"]).iter().find_map(|hit| {
            let item = hit.get("playable")?;
            if hit["stale"] == true || library::normalized(text(&item["artist"])) != name {
                return None;
            }
            Desktop::mesh_item(item.clone())
        })
    }

    fn local(&mut self, s: &Session) {
        let q = library::normalized(&self.query);
        for tab in [Tab::Artists, Tab::Albums, Tab::Lists] {
            for group in library::groups(s, tab, false) {
                let name = library::normalized(&group.title);
                if tab == Tab::Artists && name == q && self.artist.is_none() {
                    self.artist = Some(group);
                } else if name.contains(&q) {
                    self.groups.push((tab, group));
                }
            }
        }
        self.tracks = s
            .tracks
            .iter()
            .enumerate()
            .filter(|(_, t)| {
                if t.mesh_version.is_some() && !s.files.contains_key(&t.id) {
                    return false;
                }
                let fields = library::normalized(&format!(
                    "{} {} {} {}",
                    t.artist,
                    t.owner(),
                    t.title,
                    t.album
                ));
                q.split_whitespace().all(|word| fields.contains(word))
            })
            .map(|(i, _)| i)
            .collect();
    }
}

#[derive(Default)]
pub struct Manager {
    pub player_panel: usize,
    pub albums: Vec<usize>,
    pub mix: Vec<usize>,
    pub page: Option<Page>,
    pub data: Value,
    source: usize,
    batch: Option<SearchBatch>,
    return_home: bool,
    return_search: Option<(usize, String)>,
    edit: Option<(usize, &'static str)>,
    selected: Option<std::collections::BTreeSet<String>>,
    pub(super) result: Value,
    pending: Option<(String, Value, String)>,
    message: String,
    busy: bool,
    next: Option<Instant>,
    pub serial: usize,
    pub offset: usize,
}
fn items(v: &Value) -> &[Value] {
    v.as_array().map(Vec::as_slice).unwrap_or_default()
}
fn text(v: &Value) -> &str {
    v.as_str().unwrap_or_default()
}
fn n(v: &Value) -> u64 {
    v.as_u64().unwrap_or_default()
}
fn bytes(v: &Value) -> String {
    let b = n(v);
    if b >= 1048576 {
        format!("{:.1} МБ", b as f64 / 1048576.)
    } else {
        format!("{} КБ", b / 1024)
    }
}
fn chip(id: &'static str, i: usize, title: &'static str, selected: bool) -> Stateful<Div> {
    row()
        .id((id, i))
        .px_3()
        .py_2()
        .rounded_lg()
        .text_sm()
        .cursor_pointer()
        .when(selected, |s| s.bg(rgb(ORANGE)).text_color(rgb(INK)))
        .when(!selected, |s| {
            s.bg(rgba(0x88888820)).hover(|s| s.bg(rgba(0x88888845)))
        })
        .child(title)
}
fn line(title: impl Into<SharedString>, detail: impl Into<SharedString>, muted: u32) -> Div {
    row()
        .gap_2()
        .py_2()
        .border_b_1()
        .border_color(rgba(0x88888830))
        .child(
            column()
                .flex_1()
                .min_w_0()
                .gap_1()
                .child(div().truncate().child(title.into()))
                .child(label(detail).text_color(rgb(muted)).truncate()),
        )
}

fn request(api: &api::Api, path: &str, body: Option<&Value>) -> Result<Value, String> {
    let reply = match body {
        Some(body) => api.post(path, body),
        None => api.read(path),
    }
    .map_err(|_| "Нет соединения с SideB")?;
    let status = reply.status();
    if path == "settings/utp" && body.is_none() && status.as_u16() == 404 {
        return Ok(Value::Null);
    }
    let reply = checked(reply)?;
    let raw = reply.bytes().map_err(|_| "Ответ прерван")?;
    if raw.is_empty() {
        return Ok(Value::Null);
    }
    serde_json::from_slice(&raw).map_err(|_| "Не удалось прочитать ответ SideB".into())
}

fn checked(reply: reqwest::blocking::Response) -> Result<reqwest::blocking::Response, String> {
    if !reply.status().is_success() {
        let status = reply.status();
        let detail = reply.text().unwrap_or_default();
        return Err(if detail.is_empty() || detail.starts_with('<') {
            format!("Ошибка · {status}")
        } else {
            detail.chars().take(240).collect()
        });
    }
    Ok(reply)
}

fn next_frame(
    input: &mut impl Iterator<Item = serde_json::Result<Value>>,
) -> Result<Value, String> {
    let frame = input
        .next()
        .ok_or("Ответ SiftMesh прерван")?
        .map_err(|_| "Некорректный ответ SiftMesh")?;
    if let Some(error) = frame["error"].as_str() {
        return Err(error.to_owned());
    }
    if !frame["hits"].is_array() {
        return Err("Нет списка результатов SiftMesh".into());
    }
    Ok(frame)
}

impl Session {
    pub(super) fn remember_mesh(
        &mut self,
        tracks: impl IntoIterator<Item = api::Track>,
    ) -> Option<usize> {
        let mut known: std::collections::HashMap<_, _> = self
            .tracks
            .iter()
            .enumerate()
            .filter(|(_, track)| track.mesh_version.is_some())
            .map(|(index, track)| (track.id.clone(), index))
            .collect();
        let mut first = None;
        for track in tracks {
            let index = *known.entry(track.id.clone()).or_insert(self.tracks.len());
            if index == self.tracks.len() {
                self.tracks.push(track);
            } else {
                self.tracks[index] = track;
            }
            first.get_or_insert(index);
        }
        first
    }
}
impl Desktop {
    pub(super) fn catalog_tracks(data: &Value, artist: &str, album: &str) -> Vec<api::Track> {
        let artist = library::normalized(artist);
        let album = library::normalized(album);
        items(&data["hits"])
            .iter()
            .filter(|hit| hit["stale"] != true && !artist.is_empty())
            .filter_map(|hit| Self::mesh_item(hit.get("playable")?.clone()))
            .filter(|track| {
                library::normalized(&track.artist) == artist
                    && (album.is_empty() || library::normalized(&track.album) == album)
            })
            .collect()
    }

    pub fn show_page(&mut self, page: Page, w: &mut Window, cx: &mut Context<Self>) {
        if self.session.is_none() {
            return;
        }
        w.blur(cx);
        if self.manager.page != Some(page) {
            let return_home = page == Page::Player && self.manager.page == Some(Page::Home);
            let search = if self.manager.page == Some(Page::Search) && page.settings() {
                Some((self.manager.source, self.query.read(cx).value().to_string()))
            } else {
                self.manager.return_search.take()
            };
            self.leave_management(w, cx);
            self.open_page(page, cx);
            self.manager.return_home = return_home;
            if page.settings() {
                self.manager.return_search = search;
            } else if page == Page::Search
                && let Some((source, text)) = search
            {
                self.manager.source = source;
                self.query
                    .update(cx, |field, cx| field.set_value(text, w, cx));
            }
        }
    }
    pub fn settings(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if self.session.is_none() {
            return;
        }
        if Self::compact(w.viewport_size()) {
            w.resize(self.full_size);
        }
        if !self.manager.page.is_some_and(Page::settings) {
            self.show_page(Page::General, w, cx)
        }
    }
    pub fn close_page(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if self.manager.return_home {
            self.show_page(Page::Home, w, cx)
        } else if self.manager.return_search.is_some() {
            self.show_page(Page::Search, w, cx)
        } else {
            self.leave_management(w, cx)
        }
    }
    pub fn leave_management(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if self.manager.page.is_none() {
            return;
        }
        self.lib.lyrics.clear();
        self.manager = Manager {
            serial: self.manager.serial + 1,
            ..Default::default()
        };
        if self.lib.tab == Tab::Queue {
            self.filter(cx)
        }
        for field in [&self.query, &self.secret] {
            field.update(cx, |v, cx| v.set_value("", w, cx));
        }
        cx.notify();
    }
    pub fn open_page(&mut self, page: Page, cx: &mut Context<Self>) {
        if self
            .session
            .as_ref()
            .is_none_or(|s| s.offline && !page.local())
        {
            return;
        }
        self.manager = Manager {
            page: Some(page),
            serial: self.manager.serial + 1,
            source: if page == Page::Search {
                ALL
            } else {
                self.manager.source
            },
            ..Default::default()
        };
        if page == Page::Home {
            self.prepare_home(cx);
        }
        if page == Page::Playback {
            self.outputs = sound::outputs()
        }
        if !page.paths().is_empty() {
            self.update_panel(None, cx)
        } else {
            cx.notify()
        }
    }
    pub fn poll_management(&mut self, cx: &mut Context<Self>) {
        if self.manager.next.is_some_and(|t| Instant::now() >= t)
            && !self.manager.busy
            && self.manager.pending.is_none()
            && self.manager.selected.is_none()
        {
            self.update_panel(None, cx)
        }
    }
    fn update_panel(&mut self, action: Option<(String, Option<Value>)>, cx: &mut Context<Self>) {
        let Some(page) = self.manager.page else {
            return;
        };
        let Some(s) = &self.session else { return };
        let api = s.api.clone();
        let epoch = self.epoch;
        let m = &mut self.manager;
        m.next = None;
        m.busy = true;
        m.pending = None;
        m.serial += 1;
        let serial = m.serial;
        let blocked = action.as_ref().and_then(|(path, b)| {
            let b = b.as_ref()?;
            (path == "siftmesh/community/trust" && b["policy"] == "blocked")
                .then(|| b["author"].clone())
        });
        let edited = action
            .as_ref()
            .is_some_and(|(path, _)| path.starts_with("tracks/"));
        let sharing = action.as_ref().is_some_and(|(path, body)| {
            path == "siftmesh/community" && body.as_ref().is_some_and(|b| b.get("mode").is_some())
        });
        let searching = page == Page::Search
            && action
                .as_ref()
                .is_some_and(|(path, _)| path == "siftmesh/query");
        if action.is_some() {
            m.message.clear()
        }
        if searching {
            m.result = Value::Null;
            m.offset = 0
        }
        cx.notify();
        let task = cx.background_spawn(async move {
            let mut data = json!({});
            let mut error = String::new();
            let response = if let Some((path, body)) = action {
                match request(&api, &path, body.as_ref()) {
                    Ok(v) => Some(v),
                    Err(e) => {
                        error = e;
                        None
                    }
                }
            } else {
                None
            };
            for &path in page.paths() {
                match request(&api, path, None) {
                    Ok(value) => data[path] = value,
                    Err(e) => {
                        if error.is_empty() {
                            error = format!("{path} · {e}")
                        }
                    }
                }
            }
            (data, response, error)
        });
        cx.spawn(async move |view, cx| {
            let (data, response, error) = task.await;
            _ = view.update(cx, |v, cx| {
                let m = &mut v.manager;
                if epoch != v.epoch || serial != m.serial || m.page != Some(page) {
                    return;
                }
                m.busy = false;
                m.data = data;
                if searching {
                    m.result = response.unwrap_or_default();
                    m.message = if m.result["partial"] == true {
                        "Получены ответы от части узлов".into()
                    } else {
                        String::new()
                    };
                } else if response.is_some() {
                    if let Some(author) = blocked
                        && let Some(hits) = m
                            .batch
                            .as_mut()
                            .and_then(|b| b.reply.as_mut()?.as_mut().ok())
                            .unwrap_or(&mut m.result)
                            .get_mut("hits")
                            .and_then(Value::as_array_mut)
                    {
                        hits.retain(|hit| hit["author"] != author);
                        if let Some(batch) = &mut m.batch {
                            batch.remote = batch.mesh_artist();
                        }
                    }
                    if sharing {
                        m.selected = None;
                        m.offset = 0;
                    }
                    if edited {
                        m.edit = None;
                    }
                    m.message = if edited {
                        "Правка сохранена. Обновите медиатеку.".into()
                    } else {
                        "Готово".into()
                    }
                }
                if !error.is_empty() {
                    m.message = error
                }
                if matches!(
                    page,
                    Page::Jobs | Page::Shares | Page::Operations | Page::Network
                ) {
                    m.next = Some(
                        Instant::now()
                            + Duration::from_secs(if page == Page::Jobs { 3 } else { 8 }),
                    );
                }
                cx.notify()
            });
        })
        .detach()
    }
    fn post_panel(&mut self, path: &str, body: Value, cx: &mut Context<Self>) {
        self.update_panel(Some((path.into(), Some(body))), cx)
    }
    fn confirm(&mut self, path: &str, body: Value, message: String, cx: &mut Context<Self>) {
        self.manager.pending = Some((path.into(), body, message));
        cx.notify()
    }
    pub fn search_everywhere(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        let q = self.search.read(cx).value().to_string();
        self.show_page(Page::Search, w, cx);
        self.manager.source = ALL;
        self.query.update(cx, |field, cx| {
            field.set_value(q, w, cx);
            field.focus(w, cx)
        });
        self.submit_search(w, cx);
    }

    pub fn submit_search(&mut self, _w: &mut Window, cx: &mut Context<Self>) {
        let q = self.query.read(cx).value().trim().to_owned();
        if q.is_empty() {
            return;
        }
        if self.manager.page == Some(Page::Jobs) {
            self.confirm(
                "jobs",
                json!({"magnet":q,"authorized":true}),
                "Подтверждаю право на загрузку и обмен данными с пирами по этой magnet-ссылке."
                    .into(),
                cx,
            );
            return;
        }
        if let Some((index, key)) = self.manager.edit {
            if let Some(t) = self.session.as_ref().and_then(|s| s.tracks.get(index)) {
                let mut patch = json!({"revision":t.revision,"title":t.title,"manualFields":[key]});
                patch[key] = json!(q);
                self.confirm(&format!("tracks/{}",t.id),patch,format!("Сохранить правку для «{} — {}» в библиотеке? Исходный файл останется без изменений.",t.artist,t.title),cx);
            }
            return;
        }
        if self.manager.page != Some(Page::Search) {
            return;
        }
        let Some(s) = &self.session else { return };
        let m = &mut self.manager;
        m.serial += 1;
        m.message.clear();
        m.offset = 0;
        m.pending = None;
        m.result = Value::Null;
        m.busy = false;
        let id = m.serial;
        let mut batch = SearchBatch {
            id,
            all: m.source == ALL,
            query: q.clone(),
            ..Default::default()
        };
        if matches!(m.source, ALL | LOCAL) {
            batch.local(s);
        }
        let cover = batch.artist.as_ref().and_then(|g| g.artwork(s));
        let api = (!s.offline && m.source != LOCAL).then(|| s.api.clone());
        m.batch = Some(batch);
        if let Some(i) = cover {
            self.load_cover(i, false, cx);
        }
        cx.notify();
        let Some(api) = api else { return };
        let epoch = self.epoch;
        cx.spawn(async move |view, cx| {
            let mut task = cx.background_spawn(async move {
                let response = api
                    .json_post("siftmesh/community/search", &json!({"text": q}))
                    .header("Accept", "application/x-ndjson")
                    .send()
                    .map_err(|_| "Нет соединения с SideB".to_owned())
                    .and_then(checked);
                match response {
                    Err(e) => (Err(e), None),
                    Ok(response) => {
                        let mut input = serde_json::Deserializer::from_reader(
                            std::io::BufReader::new(response),
                        )
                        .into_iter::<Value>();
                        (next_frame(&mut input), Some(input))
                    }
                }
            });
            loop {
                let (reply, input) = task.await;
                let more = reply.as_ref().is_ok_and(|v| v["preview"].is_string());
                let active = view
                    .update(cx, |v, cx| {
                        if let Some(b) = &mut v.manager.batch
                            && b.id == id
                            && epoch == v.epoch
                        {
                            if !more && v.manager.source == MESH {
                                v.manager.offset = 0;
                            }
                            b.reply = Some(reply);
                            b.remote = b.mesh_artist();
                            if let Some(track) = &b.remote
                                && track.cover == Some(true)
                                && (v.manager.source == MESH
                                    || b.artist
                                        .as_ref()
                                        .and_then(|g| g.artwork(v.session.as_ref()?))
                                        .is_none())
                            {
                                let key = track.cover_key().to_owned();
                                let id = track.id.clone();
                                v.fetch_cover(key, id, 640, cx);
                            }
                            cx.notify();
                            return true;
                        }
                        false
                    })
                    .unwrap_or(false);
                if !active || !more {
                    break;
                }
                let Some(mut input) = input else { break };
                task = cx.background_spawn(async move { (next_frame(&mut input), Some(input)) });
            }
        })
        .detach();
    }

    fn open_search_artist(
        &mut self,
        name: &str,
        key: &str,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.manager.source != LOCAL
            && let Some(s) = &mut self.session
            && !s.offline
            && let Some(data) = self
                .manager
                .batch
                .as_ref()
                .and_then(|b| b.reply.as_ref()?.as_ref().ok())
            && data["preview"].is_null()
        {
            s.remember_mesh(Self::catalog_tracks(data, name, ""));
        }
        self.navigate(Tab::Artists, Some(key.to_owned()), w, cx);
    }

    fn select_source(&mut self, source: usize, cx: &mut Context<Self>) {
        let keep = self
            .manager
            .batch
            .as_ref()
            .is_some_and(|b| b.query == self.query.read(cx).value().trim() && b.all);
        if !keep {
            self.open_page(Page::Search, cx);
        }
        if self.manager.busy {
            self.manager.serial += 1;
            self.manager.busy = false;
        }
        self.manager.source = source;
        self.manager.offset = 0;
        self.manager.result = Value::Null;
        self.manager.message.clear();
        cx.notify();
    }
    pub fn clear_old_search(&mut self, cx: &mut Context<Self>) {
        if self.manager.page == Some(Page::Search)
            && self
                .manager
                .batch
                .as_ref()
                .is_some_and(|b| b.query != self.query.read(cx).value().trim())
        {
            let source = self.manager.source;
            self.open_page(Page::Search, cx);
            self.manager.source = source;
        }
    }

    #[cfg(feature = "smoke")]
    pub fn check_search(&self) -> bool {
        let batch = self.manager.batch.as_ref().expect("No combined search");
        assert_eq!(batch.tracks.len(), 3);
        assert_eq!(batch.artist.as_ref().unwrap().title, "Test");
        assert!(
            !batch
                .groups
                .iter()
                .any(|(tab, g)| *tab == Tab::Artists && g.title == "Test")
        );
        let Some(reply) = &batch.reply else {
            return false;
        };
        if reply.as_ref().unwrap()["preview"].is_string() {
            assert!(batch.mesh_artist().is_none());
            return false;
        }
        assert_eq!(batch.remote.as_ref().unwrap().title, "Discovered");
        true
    }
    pub(super) fn mesh_item(mut item: Value) -> Option<api::Track> {
        let id = text(&item["id"]);
        if !id
            .split_once('-')
            .filter(|(source, _)| matches!(*source, "mesh" | "nas" | "mac"))
            .map(|(_, hash)| hash)
            .is_some_and(|hash| hash.len() == 32 && hash.bytes().all(|b| b.is_ascii_hexdigit()))
            || !text(&item["meshVersion"])
                .split_once('-')
                .is_some_and(|(hash, index)| {
                    hash.len() == 64
                        && hash.bytes().all(|b| b.is_ascii_hexdigit())
                        && index.parse::<u16>().is_ok()
                })
        {
            return None;
        }
        item["format"] = json!("Torrent v2");
        item["localFile"] = Value::Null;
        serde_json::from_value(item).ok()
    }
    pub(super) fn mesh_track(&mut self, item: Value, now: bool, cx: &mut Context<Self>) {
        let Some(s) = &mut self.session else { return };
        let Some(t) = Self::mesh_item(item) else {
            self.manager.message = "Некорректная запись SiftMesh".into();
            cx.notify();
            return;
        };
        let artist = t.artist.trim().to_lowercase();
        let result = self
            .manager
            .batch
            .as_ref()
            .and_then(|b| b.reply.as_ref()?.as_ref().ok())
            .unwrap_or(&self.manager.result);
        let matches = Self::catalog_tracks(result, &artist, "");
        let i = s.remember_mesh(std::iter::once(t).chain(matches)).unwrap();
        if now {
            self.end_radio();
            self.lib.queue = vec![i];
            self.lib.cursor = 0;
            self.play(i, cx);
        } else {
            self.enqueue(i, cx)
        }
    }
    pub fn management_panel(&self, cx: &mut Context<Self>) -> Div {
        let (bg, fg, muted, _, accent) = self.palette();
        let m = &self.manager;
        let page = m.page.unwrap();
        let s = self.session.as_ref().unwrap();
        let mut body = column()
            .p_6()
            .h_full()
            .flex_1()
            .min_w_0()
            .gap_4()
            .bg(rgb(bg))
            .text_color(rgb(fg))
            .child(
                row()
                    .gap_3()
                    .when(page != Page::Home, |r| {
                        r.child(
                            deck::tool(
                                "return",
                                gpui_kit::assets::IconName::ArrowLeft,
                                "Назад · Esc",
                                muted,
                            )
                            .on_click(cx.listener(|v, _, w, cx| v.close_page(w, cx))),
                        )
                    })
                    .child(heading().flex_1().text_2xl().child(if page.settings() {
                        "Настройки"
                    } else {
                        page.name()
                    }))
                    .child(
                        label(if m.busy {
                            "Обновляем…"
                        } else if page.local() && !matches!(page, Page::Search | Page::Home) {
                            "На этом Mac"
                        } else if s.api.local {
                            "Локальная библиотека"
                        } else {
                            "Сервер SideB"
                        })
                        .text_color(rgb(muted)),
                    )
                    .when(!page.local(), |r| {
                        r.child(
                            deck::tool(
                                "refresh-panel",
                                gpui_kit::assets::IconName::RefreshCw,
                                "Обновить",
                                muted,
                            )
                            .on_click(cx.listener(|v, _, w, cx| {
                                if v.manager.page == Some(Page::Search) {
                                    v.submit_search(w, cx)
                                } else {
                                    v.update_panel(None, cx)
                                }
                            })),
                        )
                    }),
            );
        if page.settings() {
            let mut tabs = row()
                .gap_4()
                .flex_wrap()
                .border_b_1()
                .border_color(rgba(0x88888835));
            for target in Page::SETTINGS {
                if !s.offline || target.local() {
                    tabs = tabs.child(self.page_tab(target, cx));
                }
            }
            body = body.child(tabs);
            if s.offline {
                body = body.child(
                    label("Настройки сети и источников доступны после подключения к серверу.")
                        .text_color(rgb(muted)),
                );
            }
        }
        if let Some((_, _, question)) = &m.pending {
            return body.child(
                column()
                    .p_5()
                    .rounded_xl()
                    .gap_4()
                    .bg(rgba(0x88888820))
                    .child(question.clone())
                    .child(
                        row()
                            .gap_3()
                            .child(chip("cancel", 0, "Отмена", false).on_click(cx.listener(
                                |v, _, _, cx| {
                                    v.manager.pending = None;
                                    cx.notify()
                                },
                            )))
                            .child(
                                chip("confirm", 0, "Подтверждаю", true).on_click(cx.listener(
                                    |v, _, _, cx| {
                                        if let Some((path, data, _)) = v.manager.pending.take() {
                                            v.post_panel(&path, data, cx)
                                        }
                                    },
                                )),
                            ),
                    ),
            );
        }
        if !m.message.is_empty() {
            body = body.child(label(m.message.clone()).text_color(rgb(accent)))
        }
        let mut panel = column().gap_3().flex_shrink_0().pb_4();
        let d = &m.data;
        let q = self.query.read(cx).value().trim().to_lowercase();
        let mut total = 0;
        match page {
            Page::Operations => {
                let ops = &d["operations"];
                let mesh = &d["siftmesh"];
                panel = panel
                    .child(
                        line(
                            library::track_count(
                                s.tracks.iter().filter(|t| t.mesh_version.is_none()).count(),
                            ),
                            text(&ops["scan"]).to_owned(),
                            muted,
                        )
                        .child(chip("scan", 0, "Сканировать", false).on_click(
                            cx.listener(|v, _, _, cx| v.post_panel("scan", json!({}), cx)),
                        ))
                        .child(
                            chip("reload", 0, "Загрузить изменения", false).on_click(cx.listener(
                                |v, _, w, cx| {
                                    v.leave_management(w, cx);
                                    v.refresh(cx)
                                },
                            )),
                        ),
                    )
                    .child(
                        line(
                            "Анализ звука",
                            format!(
                                "Chromaprint · {} из {}    Энергия · {}    Обложки · {}",
                                n(&mesh["done"]),
                                n(&mesh["total"]),
                                n(&ops["counts"]["real"]),
                                n(&ops["counts"]["ready"])
                            ),
                            muted,
                        )
                        .child(chip("analyze", 0, "Анализировать", false).on_click(
                            cx.listener(|v, _, _, cx| v.post_panel("siftmesh", json!({}), cx)),
                        ))
                        .child(
                            chip("retry", 0, "Повторить ошибки", false).on_click(cx.listener(
                                |v, _, _, cx| v.post_panel("operations/audio", json!({}), cx),
                            )),
                        ),
                    );
                for issue in items(&ops["issues"]) {
                    panel = panel.child(line(
                        format!("{} · {}", text(&issue[0]), text(&issue[1])),
                        text(&issue[2]).to_owned(),
                        muted,
                    ));
                }
            }
            Page::Home => panel = self.home(cx),
            Page::Player => return body.child(self.turntable(cx)),
            Page::General | Page::Playback | Page::Storage => {
                return body.child(self.sound_panel(page, cx));
            }
            Page::Metadata => {
                if let Some(on) = d["enrichment"]["enabled"].as_bool() {
                    panel = panel.child(
                        line(
                            "Автоподбор метаданных",
                            "Поиск альбомов во внешних каталогах",
                            muted,
                        )
                        .child(
                            chip(
                                "enrich",
                                0,
                                if on {
                                    "Выключить"
                                } else {
                                    "Включить"
                                },
                                on,
                            )
                            .on_click(cx.listener(
                                move |v, _, _, cx| {
                                    v.post_panel("enrichment", json!({"enabled":!on}), cx)
                                },
                            )),
                        ),
                    );
                }
                if let Some((index, key)) = m.edit
                    && let Some(t) = s.tracks.get(index)
                {
                    panel = panel.child(format!("{} — {}", t.artist, t.title)).child(
                        row()
                            .gap_2()
                            .child(div().flex_1().child(Input::new(&self.query)))
                            .child(
                                chip("save-meta", 0, "Сохранить", true)
                                    .on_click(cx.listener(|v, _, w, cx| v.submit_search(w, cx))),
                            )
                            .child(chip("close-meta", 0, "Отмена", false).on_click(cx.listener(
                                |v, _, _, cx| {
                                    v.manager.edit = None;
                                    cx.notify()
                                },
                            ))),
                    );
                    if key != "title" {
                        panel = panel.child(
                            label("Правка сохраняется только в каталоге").text_color(rgb(muted)),
                        )
                    }
                } else if let Some(i) = self.current
                    && let Some(t) = s
                        .tracks
                        .get(i)
                        .filter(|t| t.revision.is_some() && t.mesh_version.is_none())
                {
                    let mut controls = row().gap_1().flex_wrap();
                    for (j, (key, name, value)) in [
                        ("title", "Название", t.title.as_str()),
                        ("artist", "Артист", t.artist.as_str()),
                        ("album", "Альбом", t.album.as_str()),
                        (
                            "albumArtist",
                            "Артист альбома",
                            t.album_artist.as_deref().unwrap_or_default(),
                        ),
                        ("genre", "Жанр", t.genre.as_deref().unwrap_or_default()),
                        ("date", "Дата", t.date.as_deref().unwrap_or_default()),
                    ]
                    .into_iter()
                    .enumerate()
                    {
                        let value = value.to_owned();
                        controls = controls.child(chip("edit-track", j, name, false).on_click(
                            cx.listener(move |v, _, w, cx| {
                                v.manager.edit = Some((i, key));
                                v.query.update(cx, |field, cx| {
                                    field.set_value(value.clone(), w, cx);
                                    field.focus(w, cx)
                                });
                                cx.notify()
                            }),
                        ));
                    }
                    panel = panel
                        .child(line(
                            "Изменить текущий трек",
                            format!("{} — {}", t.artist, t.title),
                            muted,
                        ))
                        .child(controls);
                } else if !m.busy {
                    panel = panel.child(
                        label("Включите трек из библиотеки, чтобы изменить его метаданные.")
                            .text_color(rgb(muted)),
                    );
                }
            }
            Page::Tracker => {
                panel = panel
                    .child(line(
                        "RuTracker",
                        if d["settings/rutracker"]["configured"] == true {
                            "Подключён"
                        } else {
                            "Для поиска нужна сессия"
                        },
                        muted,
                    ))
                    .child(
                        row()
                            .gap_2()
                            .child(div().flex_1().child(Input::new(&self.secret)))
                            .child(chip("cookie", 0, "Сохранить", false).on_click(cx.listener(
                                |v, _, w, cx| {
                                    let cookie = v.secret.read(cx).value().to_string();
                                    v.secret.update(cx, |f, cx| f.set_value("", w, cx));
                                    if !cookie.is_empty() {
                                        v.post_panel(
                                            "settings/rutracker",
                                            json!({"cookie":cookie}),
                                            cx,
                                        )
                                    }
                                },
                            ))),
                    );
            }
            Page::Search => {
                let mut sources = row().gap_1().flex_wrap();
                for (i, name) in [(ALL, "Все"), (LOCAL, "Медиатека"), (MESH, "SiftMesh")]
                {
                    if !s.offline {
                        sources = sources.child(
                            chip("source", i, name, m.source == i)
                                .on_click(cx.listener(move |v, _, _, cx| v.select_source(i, cx))),
                        );
                    }
                }
                body = body.child(sources).child(
                    row()
                        .gap_2()
                        .child(div().flex_1().child(Input::new(&self.query)))
                        .child(
                            chip("search-net", 0, "Найти", true)
                                .on_click(cx.listener(|v, _, w, cx| v.submit_search(w, cx))),
                        ),
                );
                if m.source == MESH
                    && m.batch.is_none()
                    && let Some(t) = self
                        .current
                        .and_then(|i| s.tracks.get(i))
                        .filter(|t| t.mesh_version.is_none())
                {
                    let id = t.id.clone();
                    body = body.child(
                        line(
                            "Распознать текущий трек",
                            "Запрос по отпечатку Chromaprint",
                            muted,
                        )
                        .child(
                            chip("identify", 0, "Распознать", false).on_click(cx.listener(
                                move |v, _, _, cx| {
                                    v.post_panel(
                                        "siftmesh/query",
                                        json!({"mode":"identify","id":id}),
                                        cx,
                                    )
                                },
                            )),
                        ),
                    );
                }
                let all = m.source == ALL;
                if m.source != LOCAL && !s.offline {
                    body = body.child(
                        label("В SiftMesh участникам видны текст запроса и IP.")
                            .text_color(rgb(muted)),
                    );
                }
                if let Some(b) = &m.batch
                    && m.offset == 0
                {
                    let local = b.artist.as_ref().filter(|_| m.source != MESH);
                    let remote = b
                        .remote
                        .as_ref()
                        .filter(|_| m.source != LOCAL && !s.offline);
                    let art = local
                        .and_then(|g| g.artwork(s))
                        .map(|i| s.tracks[i].cover_key())
                        .or_else(|| remote.map(api::Track::cover_key));
                    let artist = local.map(|g| (g.title.clone(), g.key.clone())).or_else(|| {
                        let track = remote?;
                        Some((track.artist.clone(), track.credits().first()?.0.clone()))
                    });
                    if let Some((name, key)) = artist {
                        panel = panel.child(
                            row()
                                .id("search-artist")
                                .gap_4()
                                .p_3()
                                .rounded_xl()
                                .bg(rgba(0x88888818))
                                .hover(|v| v.bg(rgba(0x88888830)))
                                .cursor_pointer()
                                .child(self.artwork_for(art, 68., true, &name))
                                .child(
                                    column()
                                        .flex_1()
                                        .min_w_0()
                                        .gap_1()
                                        .child(
                                            div()
                                                .text_xl()
                                                .font_weight(FontWeight::BOLD)
                                                .truncate()
                                                .child(name.clone()),
                                        )
                                        .child(label("Исполнитель").text_color(rgb(muted))),
                                )
                                .child(deck::icon(gpui_kit::assets::IconName::ChevronRight, muted))
                                .on_click(cx.listener(move |v, _, w, cx| {
                                    v.open_search_artist(&name, &key, w, cx)
                                })),
                        );
                    }
                }
                if let Some(b) = &m.batch
                    && matches!(m.source, ALL | LOCAL)
                    && (!b.tracks.is_empty() || !b.groups.is_empty() || b.artist.is_none())
                {
                    let count = b.tracks.len() + b.groups.len();
                    let preview = all && !s.offline;
                    if !preview {
                        total = count;
                    }
                    let limit = if preview { 8 } else { 30 };
                    let mut head = row().gap_3().child(format!("Медиатека · {count}"));
                    if count > limit && preview {
                        head = head.child(
                            chip("more", LOCAL, "Все", false)
                                .on_click(cx.listener(|v, _, _, cx| v.select_source(LOCAL, cx))),
                        );
                    }
                    panel = panel.child(head);
                    let shown = if preview && count > limit {
                        b.groups.len().min(limit - b.tracks.len().min(4))
                    } else {
                        b.groups.len()
                    };
                    for (i, (tab, g)) in b
                        .groups
                        .iter()
                        .take(shown)
                        .enumerate()
                        .skip(m.offset)
                        .take(limit)
                    {
                        let tab = *tab;
                        let key = g.key.clone();
                        panel = panel.child(
                            line(
                                g.title.clone(),
                                if g.sub.is_empty() {
                                    tab.name().to_owned()
                                } else {
                                    format!("{} · {}", tab.name(), g.sub)
                                },
                                muted,
                            )
                            .child(
                                chip("open-group", i, "Открыть", false).on_click(cx.listener(
                                    move |v, _, w, cx| v.navigate(tab, Some(key.clone()), w, cx),
                                )),
                            ),
                        );
                    }
                    for &i in b
                        .tracks
                        .iter()
                        .skip(m.offset.saturating_sub(shown))
                        .take(limit.saturating_sub(shown.saturating_sub(m.offset)))
                    {
                        let Some(t) = s.tracks.get(i) else { continue };
                        panel = panel.child(
                            line(
                                t.title.clone(),
                                format!("{} · {}", t.artist, t.album),
                                muted,
                            )
                            .child(chip("play-local", i, "Слушать", true).on_click(cx.listener(
                                move |v, _, _, cx| {
                                    v.end_radio();
                                    v.lib.queue = vec![i];
                                    v.lib.cursor = 0;
                                    v.play(i, cx)
                                },
                            )))
                            .child(
                                chip("later-local", i, "+ В очередь", false)
                                    .on_click(cx.listener(move |v, _, _, cx| v.enqueue(i, cx))),
                            ),
                        );
                    }
                }
                if !s.offline && m.source != LOCAL && (m.batch.is_some() || !m.result.is_null()) {
                    let reply = m.batch.as_ref().and_then(|b| b.reply.as_ref());
                    let result = if !m.result.is_null() {
                        Some(&m.result)
                    } else {
                        match reply {
                            Some(Ok(value)) => Some(value),
                            Some(Err(e)) => {
                                panel = panel.child(
                                    row()
                                        .gap_2()
                                        .child(
                                            label(format!("SiftMesh · {e}")).text_color(rgb(muted)),
                                        )
                                        .child(
                                            chip("source-settings", MESH, "Настройки", false)
                                                .on_click(cx.listener(|v, _, w, cx| {
                                                    v.show_page(Page::Network, w, cx)
                                                })),
                                        ),
                                );
                                None
                            }
                            None => {
                                panel =
                                    panel.child(label("SiftMesh · Ищем…").text_color(rgb(muted)));
                                None
                            }
                        }
                    };
                    if let Some(result) = result {
                        let hits = items(&result["hits"]);
                        if !all {
                            total = hits.len();
                        }
                        let limit = if all { 6 } else { 30 };
                        let mut head = row().gap_3().child(format!("SiftMesh · {}", hits.len()));
                        if hits.len() > limit && all {
                            head = head.child(chip("more", MESH, "Все", false).on_click(
                                cx.listener(move |v, _, _, cx| v.select_source(MESH, cx)),
                            ));
                        }
                        if let Some(preview) = result["preview"].as_str() {
                            head = head.child(
                                label(if preview == "cache" {
                                    "Из кеша · Обновляем…"
                                } else {
                                    "Проверяем доступность…"
                                })
                                .text_color(rgb(muted)),
                            );
                        } else if result["partial"] == true || result["status"] == "partial" {
                            head = head.child(label("Неполная выдача").text_color(rgb(muted)));
                        }
                        panel = panel.child(head);
                        for (i, hit) in hits.iter().enumerate().skip(m.offset).take(limit) {
                            let card = if hit["card"].is_object() {
                                &hit["card"]
                            } else if hit["fields"].is_object() {
                                &hit["fields"]
                            } else if hit["playable"].is_object() {
                                &hit["playable"]
                            } else {
                                hit
                            };
                            let title = [
                                text(&card["artist"]),
                                text(&card["albumArtist"]),
                                text(&card["title"]),
                            ]
                            .into_iter()
                            .filter(|v| !v.is_empty())
                            .collect::<Vec<_>>()
                            .join(" · ");
                            let detail =
                                format!("{}  {}", text(&card["album"]), text(&card["date"]));
                            let mut entry = line(title, detail, muted);
                            if result["preview"].is_null()
                                && let Some(author) = hit["author"].as_str()
                            {
                                let data = json!({"author":author,"policy":"blocked"});
                                entry =
                                    entry.child(chip("block", i, "Скрыть автора", false).on_click(
                                        cx.listener(move |v, _, _, cx| {
                                            v.confirm(
                                                "siftmesh/community/trust",
                                                data.clone(),
                                                "Скрыть публикации этого автора в сетевом поиске?"
                                                    .into(),
                                                cx,
                                            )
                                        }),
                                    ));
                            }
                            if result["preview"].is_null()
                                && hit["stale"] != true
                                && let Some(track) = hit.get("playable").filter(|t| t.is_object())
                            {
                                for (now, key, name) in
                                    [(true, "play", "Слушать"), (false, "later", "+ В очередь")]
                                {
                                    let track = track.clone();
                                    entry =
                                        entry.child(chip(key, i, name, now).on_click(cx.listener(
                                            move |v, _, _, cx| v.mesh_track(track.clone(), now, cx),
                                        )));
                                }
                                let body = json!({"id":track["id"],"version":track["meshVersion"],"target":160,"original":false,"upgrade":false,"economy":false});
                                entry = entry.child(chip("keep", i, "Сохранить", false).on_click(
                                    cx.listener(move |v, _, _, cx| {
                                        v.post_panel("siftmesh/saved", body.clone(), cx)
                                    }),
                                ));
                            }
                            panel = panel.child(entry);
                        }
                    }
                }
            }
            Page::Jobs => {
                body = body
                    .child(
                        chip("shares", 0, "Z-Torrent и раздачи", false)
                            .on_click(cx.listener(|v, _, w, cx| v.show_page(Page::Shares, w, cx))),
                    )
                    .child(
                        row()
                            .gap_2()
                            .child("Magnet")
                            .child(div().flex_1().child(Input::new(&self.query)))
                            .child(
                                chip("add", 0, "Добавить", true)
                                    .on_click(cx.listener(|v, _, w, cx| v.submit_search(w, cx))),
                            ),
                    );
                for saved in items(&d["siftmesh/saved"]) {
                    panel = panel.child(line(
                        text(&saved["title"]).to_owned(),
                        format!("SiftMesh · {}", text(&saved["state"])),
                        muted,
                    ));
                }
                let jobs = items(&d["jobs"]);
                total = jobs.len();
                if d["jobs"].is_array() && total == 0 && items(&d["siftmesh/saved"]).is_empty() {
                    panel = panel.child("Очередь загрузок пуста")
                }
                for (i, job) in jobs.iter().enumerate().skip(m.offset).take(30) {
                    let id = text(&job["id"]);
                    let status = text(&job["status"]);
                    let state = match status {
                        "active" => "Загрузка",
                        "done" => "Готово",
                        "paused" => "Пауза",
                        "queued" => "В очереди",
                        "failed" => "Ошибка",
                        "skipped" => "Пропущено",
                        _ => status,
                    };
                    let transfer = &job["transfer"];
                    let title = text(&job["name"]);
                    let detail = if status == "active" {
                        format!(
                            "{state} · {}%   ↓ {}/с   ↑ {}/с   Пиры · {}",
                            n(&job["progress"]),
                            bytes(&transfer["down"]),
                            bytes(&transfer["up"]),
                            n(&transfer["peers"])
                        )
                    } else {
                        format!(
                            "{state} · {}%   {} {}",
                            n(&job["progress"]),
                            text(&job["format"]),
                            text(&job["error"])
                        )
                    };
                    let mut entry = line(
                        if title.is_empty() { id } else { title }.to_owned(),
                        detail,
                        muted,
                    );
                    if matches!(status, "active" | "queued" | "paused" | "failed")
                        && id.len() == 40
                        && id.bytes().all(|b| b.is_ascii_hexdigit())
                    {
                        let (op, title) = if matches!(status, "active" | "queued") {
                            ("pause", "Пауза")
                        } else {
                            ("resume", "Продолжить")
                        };
                        let path = format!("jobs/{id}/{op}");
                        entry = entry.child(chip("job", i, title, false).on_click(
                            cx.listener(move |v, _, _, cx| v.post_panel(&path, json!({}), cx)),
                        ));
                    }
                    panel = panel.child(entry);
                }
            }
            Page::Shares => {
                let up = &d["jobs/uploads"];
                let albums = &d["siftmesh/albums"];
                body = body
                    .child(line(
                        format!("{} активных · {} пиров", n(&up["albums"]), n(&up["peers"])),
                        format!("Отдано {}   ↑ {}/с", bytes(&up["bytes"]), bytes(&up["up"])),
                        muted,
                    ))
                    .child(Input::new(&self.query));
                let utp = &d["settings/utp"];
                if utp["settings"].is_object() {
                    let mut controls = line(
                        "Z-Torrent · µTP",
                        if utp["restart"] == true {
                            "Сохранено. Перезапустите сервер или локальный SideB."
                        } else {
                            "Изменения вступят в силу после перезапуска"
                        },
                        muted,
                    );
                    for (i, (key, name)) in [
                        ("fast_start", "Быстрый старт"),
                        ("hybrid", "Гибридная отдача · эксперимент"),
                    ]
                    .into_iter()
                    .enumerate()
                    {
                        let mut settings = utp["settings"].clone();
                        let on = settings[key] == true;
                        settings[key] = json!(!on);
                        controls = controls.child(chip("utp", i, name, on).on_click(cx.listener(
                            move |v, _, _, cx| v.post_panel("settings/utp", settings.clone(), cx),
                        )));
                    }
                    panel = panel.child(controls);
                }
                if albums["enabled"] == true {
                    let auto = albums["settings"]["auto"] == true;
                    let cfg = json!({"auto":!auto,"profiles":albums["settings"]["profiles"]});
                    panel=panel.child(line("Автораздача","Включая новые альбомы в медиатеке",muted)
                        .child(chip("auto",0,if auto{"Выключить"}else{"Включить"},auto).on_click(cx.listener(move|v,_,_,cx|{
                            if auto{v.post_panel("siftmesh/albums/settings",cfg.clone(),cx)}else{
                                v.confirm("siftmesh/albums/settings",cfg.clone(),"Подтверждаю право публично раздавать все подходящие альбомы, включая будущие, с выбранными в библиотеке профилями.".into(),cx)
                            }
                        }))));
                    let mut profiles = row()
                        .gap_2()
                        .flex_wrap()
                        .child("Новые раздачи · Opus 160 и 64");
                    for (i, (key, name)) in [
                        ("artwork", "Обложка"),
                        ("original", "Оригинал"),
                        ("small_pieces", "32 КиБ до 384 МиБ"),
                    ]
                    .into_iter()
                    .enumerate()
                    {
                        let mut settings = albums["settings"].clone();
                        if !settings["profiles"][key].is_boolean() {
                            continue;
                        }
                        let on = settings["profiles"][key] == true;
                        settings["profiles"][key] = json!(!on);
                        profiles = profiles.child(chip("profile", i, name, on).on_click(
                            cx.listener(move |v, _, _, cx| {
                                if !on && key != "small_pieces" {
                                    v.confirm(
                                        "siftmesh/albums/settings",
                                        settings.clone(),
                                        format!("Добавлять «{name}» в будущие публичные раздачи?"),
                                        cx,
                                    )
                                } else {
                                    v.post_panel("siftmesh/albums/settings", settings.clone(), cx)
                                }
                            }),
                        ));
                    }
                    panel = panel.child(profiles);
                    let mut grouped = std::collections::BTreeMap::new();
                    for t in s.tracks.iter().filter(|t| t.mesh_version.is_none()) {
                        grouped
                            .entry(t.album_key())
                            .or_insert_with(Vec::new)
                            .push(t);
                    }
                    for tracks in grouped.values() {
                        let first = tracks[0];
                        let title = format!(
                            "{} — {}",
                            first.owner(),
                            if first.album.is_empty() {
                                &first.title
                            } else {
                                &first.album
                            }
                        );
                        if !title.to_lowercase().contains(&q) {
                            continue;
                        }
                        let i = total;
                        total += 1;
                        if !(m.offset..m.offset + 30).contains(&i) {
                            continue;
                        }
                        let share = &albums["shares"][&first.id];
                        let on = share.is_object();
                        let ids: Vec<_> = tracks.iter().map(|t| &t.id).collect();
                        let data = json!({"ids":ids,"publish":!on,"authorized":!on,"profiles":albums["settings"]["profiles"]});
                        let state = if share["ready"] == true {
                            "Раздаётся"
                        } else if on {
                            "Подготовка"
                        } else {
                            "Не раздаётся"
                        };
                        let prompt = format!(
                            "Подтверждаю право публично раздавать «{title}» через BitTorrent. Оригиналы · {}. Пиры увидят IP.",
                            if albums["settings"]["profiles"]["original"] == true {
                                "да"
                            } else {
                                "нет"
                            }
                        );
                        panel = panel.child(
                            line(title, format!("{state} · {} треков", tracks.len()), muted).child(
                                chip(
                                    "share",
                                    i,
                                    if on {
                                        "Остановить"
                                    } else {
                                        "Раздавать"
                                    },
                                    on,
                                )
                                .on_click(cx.listener(
                                    move |v, _, _, cx| {
                                        if on {
                                            v.post_panel("siftmesh/albums", data.clone(), cx)
                                        } else {
                                            v.confirm(
                                                "siftmesh/albums",
                                                data.clone(),
                                                prompt.clone(),
                                                cx,
                                            )
                                        }
                                    },
                                )),
                            ),
                        );
                    }
                } else if !m.busy {
                    panel = panel.child("Раздачи недоступны на этом узле")
                }
            }
            Page::Network => {
                let community = &d["siftmesh/community"];
                let storage = &d["siftmesh/volunteer"];
                let map = &d["siftmesh/community?map=true"];
                if let Some(rev) = community["revision"].as_i64() {
                    let receive = community["receive"] == true;
                    panel = panel.child(
                        line(
                            "Поиск в SiftMesh",
                            "Участники видят IP и запросы, в том числе при открытии исполнителей и альбомов",
                            muted,
                        )
                        .child(
                            chip(
                                "receive",
                                0,
                                if receive {
                                    "Выключить"
                                } else {
                                    "Включить"
                                },
                                receive,
                            )
                            .on_click(cx.listener(
                                move |v, _, _, cx| {
                                    v.post_panel(
                                        "siftmesh/community",
                                        json!({"revision":rev,"receive":!receive}),
                                        cx,
                                    )
                                },
                            )),
                        ),
                    );
                    let mode = text(&community["mode"]);
                    let active = mode != "off";
                    let status = match mode {
                        "all" => "Вся библиотека",
                        "selected" => "Выбранные альбомы",
                        _ => "Выключена",
                    };
                    panel=panel.child(line("Публикация карточек",format!("{status} · {} записей",n(&community["report"]["originals"])),muted)
                        .child(chip("publish",0,if active{"Выключить"}else{"Включить"},active).on_click(cx.listener(move|v,_,_,cx|{
                            if active {v.post_panel("siftmesh/community",json!({"revision":rev,"mode":"off"}),cx)}else{
                                v.confirm("siftmesh/community",json!({"revision":rev,"mode":"all","consent":true}),"Опубликовать метаданные и отпечатки всей библиотеки в SiftMesh? Карточки смогут хранить другие узлы.".into(),cx)
                            }
                        }))));
                }
                if let Some(rev) = community["revision"].as_i64() {
                    if let Some(selected) = &m.selected {
                        let data = json!({"mode":"selected","revision":rev,"consent":true,"albums":selected});
                        let count = selected.len();
                        body=body.child(row().gap_2().child(div().flex_1().child(Input::new(&self.query)))
                            .child(chip("close-select",0,"Отмена",false).on_click(cx.listener(|v,_,_,cx|{v.manager.selected=None;v.manager.offset=0;cx.notify()})))
                            .when(count>0,|r|r.child(chip("publish-set",0,"Опубликовать",true).on_click(cx.listener(move|v,_,_,cx|{
                                v.confirm("siftmesh/community",data.clone(),format!("Заменить текущий набор публикаций? В сеть попадут карточки и отпечатки выбранных альбомов · {count}."),cx)
                            })))));
                        panel = column()
                            .gap_2()
                            .flex_shrink_0()
                            .child(format!("Выбрано альбомов · {count}"));
                        for album in items(&community["albums"]) {
                            let key = text(&album[0]);
                            if !key.to_lowercase().contains(&q) {
                                continue;
                            }
                            let i = total;
                            total += 1;
                            if !(m.offset..m.offset + 30).contains(&i) {
                                continue;
                            }
                            let Ok(fields) = serde_json::from_str::<Value>(key) else {
                                continue;
                            };
                            let picked = selected.contains(key);
                            let key = key.to_owned();
                            panel = panel.child(
                                line(
                                    format!("{} — {}", text(&fields[1]), text(&fields[0])),
                                    format!("{} треков", n(&album[1])),
                                    muted,
                                )
                                .child(
                                    chip(
                                        "select-album",
                                        i,
                                        if picked {
                                            "Убрать"
                                        } else {
                                            "Выбрать"
                                        },
                                        picked,
                                    )
                                    .on_click(cx.listener(
                                        move |v, _, _, cx| {
                                            if let Some(set) = &mut v.manager.selected
                                                && !set.remove(&key)
                                            {
                                                set.insert(key.clone());
                                            }
                                            cx.notify()
                                        },
                                    )),
                                ),
                            );
                        }
                    } else {
                        panel = panel.child(row().child(
                            chip("select", 0, "Выбрать альбомы для публикации", false).on_click(
                                cx.listener(|v, _, _, cx| {
                                    v.manager.selected = Some(
                                        items(&v.manager.data["siftmesh/community"]["albums"])
                                            .iter()
                                            .filter(|a| n(&a[2]) > 0)
                                            .map(|a| text(&a[0]).to_owned())
                                            .collect(),
                                    );
                                    cx.notify()
                                }),
                            ),
                        ));
                    }
                }
                if m.selected.is_none() {
                    if let Some(rev) = storage["revision"].as_i64() {
                        let on = storage["enabled"] == true;
                        let quota = n(&storage["quota_mib"]).max(1);
                        panel=panel.child(line("Хранитель каталога",format!("{} карточек · {} из {quota} МиБ",n(&storage["cards"]),bytes(&storage["bytes"])),muted)
                        .child(chip("store",0,if on{"Остановить"}else{"Участвовать"},on).on_click(cx.listener(move|v,_,_,cx|{
                            let body=json!({"enabled":!on,"revision":rev,"quota_mib":quota,"consent":!on});
                            if on{v.post_panel("siftmesh/volunteer",body,cx)}else{v.confirm("siftmesh/volunteer",body,format!("Хранить и передавать публичные карточки других участников? Лимит {quota} МиБ. Узлы увидят IP."),cx)}
                        }))));
                    }
                    if let Some(rev) = storage["revision"].as_i64() {
                        let enabled = storage["enabled"] == true;
                        let mut options = row().gap_2().child("Лимит хранения");
                        for (i, (size, name)) in [
                            (64, "64 МиБ"),
                            (256, "256 МиБ"),
                            (1024, "1 ГиБ"),
                            (4096, "4 ГиБ"),
                        ]
                        .into_iter()
                        .enumerate()
                        {
                            options=options.child(chip("quota",i,name,n(&storage["quota_mib"])==size).on_click(cx.listener(move|v,_,_,cx|{
                            v.confirm("siftmesh/volunteer",json!({"revision":rev,"enabled":enabled,"consent":enabled,"quota_mib":size}),format!("Установить лимит {name} для хранения публичных карточек?"),cx)
                        })));
                        }
                        panel = panel.child(options);
                    }
                    if let Some(policies) = community["policies"].as_object() {
                        for (i, (author, policy)) in policies.iter().enumerate() {
                            let data = json!({"author":author,"policy":"neutral"});
                            panel = panel.child(
                                line(
                                    author.clone(),
                                    if policy == "trusted" {
                                        "Доверенный автор"
                                    } else {
                                        "Скрытый автор"
                                    },
                                    muted,
                                )
                                .child(
                                    chip("unblock", i, "Сбросить", false).on_click(cx.listener(
                                        move |v, _, _, cx| {
                                            v.post_panel(
                                                "siftmesh/community/trust",
                                                data.clone(),
                                                cx,
                                            )
                                        },
                                    )),
                                ),
                            );
                        }
                    }
                    panel = panel.child(format!("Соседи · {}", items(&map["neighbors"]).len()));
                    for peer in items(&map["neighbors"]) {
                        panel = panel.child(line(
                            text(&peer["peer"]).to_owned(),
                            if peer["relay"].is_null() {
                                "Прямое соединение"
                            } else {
                                "Через ретранслятор"
                            },
                            muted,
                        ))
                    }
                }
            }
            Page::History => {
                let events = items(&d["history?since=0"]);
                total = events.len();
                if !m.busy && total == 0 {
                    panel = panel.child("История пока пуста")
                }
                for (i, event) in events.iter().enumerate().skip(m.offset).take(30) {
                    let key = text(&event["track"]);
                    if let Some((index, t)) = s
                        .tracks
                        .iter()
                        .enumerate()
                        .find(|(_, t)| t.key() == key || t.id == key)
                    {
                        panel = panel.child(line(t.title.clone(), t.artist.clone(), muted).child(
                            chip("repeat", i, "Слушать", false).on_click(cx.listener(
                                move |v, _, _, cx| {
                                    v.end_radio();
                                    v.lib.queue = vec![index];
                                    v.lib.cursor = 0;
                                    v.play(index, cx)
                                },
                            )),
                        ));
                    } else {
                        panel = panel.child(line(
                            text(&event["item"]["title"]).to_owned(),
                            text(&event["item"]["artist"]).to_owned(),
                            muted,
                        ))
                    }
                }
            }
        }
        if total > 30 || m.offset > 0 {
            body = body.child(
                row()
                    .gap_3()
                    .child(chip("prev-page", 0, "Назад", false).on_click(cx.listener(
                        |v, _, _, cx| {
                            v.manager.offset = v.manager.offset.saturating_sub(30);
                            cx.notify()
                        },
                    )))
                    .child(format!(
                        "{}–{} из {total}",
                        (m.offset + 1).min(total),
                        (m.offset + 30).min(total)
                    ))
                    .when(m.offset + 30 < total, |r| {
                        r.child(chip("next-page", 0, "Дальше", false).on_click(cx.listener(
                            |v, _, _, cx| {
                                v.manager.offset += 30;
                                cx.notify()
                            },
                        )))
                    }),
            );
        }
        body.child(
            column()
                .id((
                    "management-scroll",
                    page as usize
                        + m.offset
                        + m.source * 100000
                        + m.batch.as_ref().map_or(0, |b| b.id * 1000000),
                ))
                .flex_1()
                .min_h_0()
                .overflow_y_scroll()
                .child(panel),
        )
    }
}

#[::core::prelude::v1::test]
fn search_artist_requires_an_exact_verified_credit() {
    let hit = |name: &str, stale: bool| {
        json!({"stale": stale, "playable": {
            "artist": name, "title": "Ёж", "album": "Demo", "duration": 12,
            "id": format!("mesh-{}", "a".repeat(32)),
            "meshVersion": format!("{}-0", "b".repeat(64))
        }})
    };
    let mut batch = SearchBatch {
        query: " еж ".into(),
        ..Default::default()
    };
    batch.reply = Some(Ok(json!({"hits": [hit("Ёжик",false),hit("Ёж",true)]})));
    assert!(batch.mesh_artist().is_none());
    batch.reply = Some(Ok(json!({"preview":"cache","hits":[hit("ЁЖ",false)]})));
    assert!(batch.mesh_artist().is_none());
    batch.reply = Some(Ok(json!({"hits":[hit("Ёжик",false),hit("ЁЖ",false)]})));
    let artist = batch.mesh_artist().unwrap();
    assert_eq!(artist.artist, "ЁЖ");
    assert_eq!(artist.credits()[0].0, format!("{}ёж", api::MESH_GROUP));
}
