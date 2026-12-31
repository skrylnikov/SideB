use super::*;
use gpui_kit::assets::IconName as Glyph;
use management::Page;
use serde_json::{Value, json};
use std::collections::{HashMap, HashSet};
use std::ffi::CStr;

unsafe extern "C" {
    fn sb_listening_report(bytes: *const u8, count: usize, light: bool) -> bool;
    fn sb_lyrics(path: *const c_char) -> *mut c_char;
    fn sb_free_outputs(ptr: *mut c_char);
}

#[derive(serde::Deserialize)]
pub struct LyricLine {
    pub at: f64,
    pub words: String,
}

fn recent(tracks: &[api::Track]) -> Vec<usize> {
    let mut ids: Vec<_> = (0..tracks.len())
        .filter(|&i| !tracks[i].album.is_empty() && tracks[i].mesh_version.is_none())
        .collect();
    ids.sort_by_key(|&i| std::cmp::Reverse(tracks[i].added));
    let mut seen = HashSet::new();
    ids.into_iter()
        .filter(|&i| seen.insert(tracks[i].album_key()))
        .take(5)
        .collect()
}

fn history(api: api::Api) -> Option<Vec<Value>> {
    let mut path = "history?since=0".to_owned();
    let mut events = Vec::new();
    loop {
        let page: Vec<Value> = api.get(&path).ok()?.json().ok()?;
        let next = if page.len() == 1000 {
            let last = page.last()?;
            Some(format!(
                "history?since=0&before={}&seq={}",
                last["at"].as_u64()?,
                last["seq"].as_u64()?
            ))
        } else {
            None
        };
        events.extend(page.into_iter().filter(|event| event["kind"] == "finish"));
        let Some(cursor) = next else {
            return Some(events);
        };
        if cursor == path {
            return None;
        }
        path = cursor;
    }
}

fn report_rows(events: Vec<Value>, tracks: &[api::Track]) -> Vec<Value> {
    let mut files = HashMap::new();
    for t in tracks {
        files.insert(t.id.as_str(), t);
        files.entry(t.key()).or_insert(t);
    }
    events
        .into_iter()
        .map(|event| {
            let item = &event["item"];
            let t = item["id"]
                .as_str()
                .and_then(|id| files.get(id))
                .or_else(|| files.get(event["track"].as_str()?));
            json!({
                "at":event["at"],"seconds":event["seconds"],
                "artist":item["artist"].as_str().unwrap_or_else(||t.map_or("",|t|&t.artist)),
                "album":item["album"].as_str().unwrap_or_else(||t.map_or("",|t|&t.album)),
                "title":item["title"].as_str().unwrap_or_else(||t.map_or("",|t|&t.title)),
                "year":t.and_then(|t|t.date.as_deref()),"genre":t.and_then(|t|t.genre.as_deref())
            })
        })
        .collect()
}

impl Desktop {
    pub fn report(&mut self, cx: &mut Context<Self>) {
        let Some(session) = &self.session else { return };
        if self.lib.report_loading || session.offline {
            return;
        }
        self.lib.report_loading = true;
        let epoch = self.epoch;
        let api = session.api.clone();
        let task = cx.background_spawn(async move { history(api) });
        cx.notify();
        cx.spawn(async move |view, cx| {
            let events = task.await;
            _ = view.update(cx, |v, cx| {
                if v.epoch != epoch {
                    return;
                }
                v.lib.report_loading = false;
                let Some(session) = &v.session else { return };
                let shown = events
                    .and_then(|events| {
                        serde_json::to_vec(&report_rows(events, &session.tracks)).ok()
                    })
                    .is_some_and(|bytes| unsafe {
                        sb_listening_report(bytes.as_ptr(), bytes.len(), v.light)
                    });
                if !shown {
                    v.message = "Не удалось открыть статистику"
                }
                cx.notify()
            });
        })
        .detach()
    }

    pub fn import_lyrics(&self, cx: &mut Context<Self>) {
        let stamp = (self.epoch, self.lib.generation);
        let prompt = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: false,
            prompt: Some("Открыть LRC".into()),
        });
        cx.spawn(async move |view, cx| {
            let Some(path) = prompt
                .await
                .ok()
                .and_then(Result::ok)
                .flatten()
                .and_then(|mut paths| paths.pop())
            else {
                return;
            };
            let Ok(path) = CString::new(path.as_os_str().as_encoded_bytes()) else {
                return;
            };
            let lines = unsafe {
                let ptr = sb_lyrics(path.as_ptr());
                if ptr.is_null() {
                    None
                } else {
                    let lines = serde_json::from_slice(CStr::from_ptr(ptr).to_bytes()).ok();
                    sb_free_outputs(ptr);
                    lines
                }
            };
            _ = view.update(cx, |v, cx| {
                if (v.epoch, v.lib.generation) != stamp || v.manager.page != Some(Page::Player) {
                    return;
                }
                if let Some(lines) = lines {
                    v.lib.lyrics = lines;
                    v.message = ""
                } else {
                    v.message = "Нужен файл LRC в UTF-8 до 512 КБ"
                }
                cx.notify()
            });
        })
        .detach();
    }

    pub fn prepare_home(&mut self, cx: &mut Context<Self>) {
        let Some(s) = &self.session else { return };
        self.manager.albums = recent(&s.tracks);
        if s.tracks.is_empty() {
            return;
        }
        let request = sideb_recommendations::Request {
            tracks: s.tracks.iter().map(Into::into).collect(),
            profile: s.profile.clone(),
            failed: s
                .tracks
                .iter()
                .filter(|t| t.mesh_version.is_some())
                .map(|t| t.id.clone())
                .collect(),
            discovery: self.lib.discovery,
            now: (time::OffsetDateTime::now_utc().unix_timestamp_nanos() / 1_000_000) as u64,
            seed: rand::random(),
            limit: 12,
            ..Default::default()
        };
        let stamp = (self.epoch, self.manager.serial);
        let job = cx.background_spawn(async move { request.rank() });
        cx.spawn(async move |view, cx| {
            let picks = job.await;
            _ = view.update(cx, |v, cx| {
                if (v.epoch, v.manager.serial) == stamp && v.manager.page == Some(Page::Home) {
                    v.manager.mix = picks.into_iter().map(|p| p.index).collect();
                    cx.notify()
                }
            });
        })
        .detach()
    }

    pub fn home(&self, cx: &mut Context<Self>) -> Div {
        let s = self.session.as_ref().unwrap();
        let (_, _, muted, hover, accent) = self.palette();
        let mut missing = Vec::new();
        let mut content = column().gap_4().pb_4().flex_shrink_0();
        let hero = row()
            .rounded_2xl()
            .overflow_hidden()
            .h(px(208.))
            .justify_between()
            .px_8()
            .bg(linear_gradient(
                110.,
                linear_color_stop(rgb(0xffdfb4), 0.),
                linear_color_stop(rgb(0xff6938), 1.),
            ))
            .text_color(rgb(INK))
            .child(
                column()
                    .gap_2()
                    .child(label("ПЕРСОНАЛЬНОЕ РАДИО").text_color(rgb(INK)))
                    .child(heading().text_size(px(48.)).child("Моя волна"))
                    .child(
                        row()
                            .gap_3()
                            .child(
                                Self::button(
                                    "home-play",
                                    if self.lib.mixing {
                                        "Подбираем…"
                                    } else {
                                        "Слушать"
                                    },
                                    false,
                                )
                                .on_click(cx.listener(
                                    |v, _, _, cx| v.radio(v.lib.radio.unwrap_or(0), false, cx),
                                )),
                            )
                            .child(
                                row()
                                    .id("home-modes")
                                    .gap_2()
                                    .cursor_pointer()
                                    .child(radio::MODES[self.lib.radio.unwrap_or(0)])
                                    .child(deck::icon(Glyph::ChevronRight, INK))
                                    .on_click(
                                        cx.listener(|v, _, w, cx| v.show_page(Page::Player, w, cx)),
                                    ),
                            ),
                    ),
            )
            .child(self.home_record(cx));
        content = content.child(hero);
        if let Some(i) = self.current
            && self.status != 2
        {
            let t = &s.tracks[i];
            content = content
                .child(heading().text_xl().child("Продолжить"))
                .child(
                    row()
                        .id("resume-track")
                        .gap_3()
                        .cursor_pointer()
                        .rounded_lg()
                        .hover(|r| r.bg(rgb(hover)))
                        .child(self.artwork(Some(i), 52., false, &t.album))
                        .child(
                            column()
                                .min_w_0()
                                .flex_1()
                                .child(div().truncate().child(t.title.clone()))
                                .child(label(t.artist.clone()).truncate().text_color(rgb(muted))),
                        )
                        .child(
                            label(format!("{} / {}", clock(self.elapsed), clock(t.duration)))
                                .text_color(rgb(muted)),
                        )
                        .child(deck::icon(Glyph::Play, accent))
                        .on_click(cx.listener(|v, _, _, cx| v.toggle_play(cx))),
                );
        }
        let albums = &self.manager.albums;
        if !albums.is_empty() {
            let mut cards = row().gap_3().justify_between();
            for &i in albums {
                let t = &s.tracks[i];
                let key = t.album_key();
                if self.needs_cover(t) {
                    missing.push(i)
                }
                cards = cards.child(
                    column()
                        .id(("home-album", i))
                        .w(px(140.))
                        .gap_1()
                        .cursor_pointer()
                        .hover(|r| r.opacity(0.82))
                        .child(self.artwork(Some(i), 140., false, &t.album))
                        .child(
                            div()
                                .text_sm()
                                .font_weight(FontWeight::SEMIBOLD)
                                .truncate()
                                .child(t.album.clone()),
                        )
                        .child(
                            label(t.owner().to_owned())
                                .truncate()
                                .text_color(rgb(muted)),
                        )
                        .on_click(cx.listener(move |v, _, w, cx| {
                            v.navigate(Tab::Albums, Some(key.clone()), w, cx)
                        })),
                );
            }
            content =
                content
                    .child(
                        row()
                            .justify_between()
                            .child(heading().text_xl().child(
                                if s.tracks[albums[0]].added.is_some() {
                                    "Недавно добавлены"
                                } else {
                                    "Альбомы"
                                },
                            ))
                            .child(
                                label("Все альбомы")
                                    .id("albums")
                                    .cursor_pointer()
                                    .text_color(rgb(accent))
                                    .on_click(cx.listener(|v, _, w, cx| {
                                        v.navigate(Tab::Albums, None, w, cx)
                                    })),
                            ),
                    )
                    .child(cards);
        }
        if !self.manager.mix.is_empty() {
            content = content.child(heading().text_xl().child("Для тебя"));
            for (slot, &i) in self.manager.mix.iter().take(3).enumerate() {
                let t = &s.tracks[i];
                if self.needs_cover(t) {
                    missing.push(i)
                }
                content = content.child(
                    row()
                        .id(("home-pick", slot))
                        .gap_3()
                        .cursor_pointer()
                        .rounded_lg()
                        .hover(|r| r.bg(rgb(hover)))
                        .child(self.artwork(Some(i), 46., false, &t.album))
                        .child(
                            column()
                                .flex_1()
                                .min_w_0()
                                .child(div().truncate().child(t.title.clone()))
                                .child(label(t.artist.clone()).text_color(rgb(muted)).truncate()),
                        )
                        .child(deck::icon(Glyph::Play, accent))
                        .on_click(cx.listener(move |v, _, _, cx| {
                            v.end_radio();
                            v.lib.queue = v.manager.mix.clone();
                            v.lib.cursor = slot;
                            v.play(i, cx)
                        })),
                );
            }
        }
        if s.tracks.is_empty() {
            content = content.child("Добавьте музыку в библиотеку, чтобы включить волну.")
        }
        Self::defer_art(self.epoch, missing, false, &cx.entity(), cx);
        content
    }
}

#[::core::prelude::v1::test]
fn home_groups_editions_and_history_keeps_original_credits() {
    let tracks:Vec<api::Track>=serde_json::from_value(json!([
        {"id":"a","album":"Mix","title":"A","artist":"New","format":"flac","duration":12,"albumKey":"release","added":5,"genre":"Indie","date":"2012","recording":"rec"},
        {"id":"b","album":"Mix","title":"B","artist":"Guest","format":"flac","duration":12,"albumKey":"release","added":10},
        {"id":"c","album":"Mix","title":"C","artist":"New","format":"flac","duration":12,"albumKey":"other","added":6}
    ])).unwrap();
    assert_eq!(recent(&tracks), [1, 2]);
    let rows = report_rows(
        vec![json!({"at":7,"item":{"artist":"Original"},"track":"rec"})],
        &tracks,
    );
    assert_eq!(rows[0]["artist"], "Original");
    assert_eq!(rows[0]["genre"], "Indie");
    assert_eq!(rows[0]["title"], "A");
}
