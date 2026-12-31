use super::*;
use serde::{Deserialize, Serialize};
use std::fs;
unsafe extern "C" {
    fn sb_plan(url: *const c_char, seconds: f64, index: i32, mode: i32);
    fn sb_outputs() -> *mut c_char;
    fn sb_free_outputs(ptr: *mut c_char);
    fn sb_normalize(db: f64, peak: f64);
    fn sb_route(uid: *const c_char, rate: i32);
    fn sb_advanced() -> i32;
    fn sb_volume(percent: i32);
    fn sb_eq(values: *const i32);
    fn sb_ready() -> bool;
    #[cfg(not(feature = "smoke"))]
    fn sb_title(title: *const c_char, artist: *const c_char, album: *const c_char);
    fn sb_command() -> i32;
}
#[derive(Serialize, Deserialize)]
pub struct Sound {
    pub transition: i32,
    pub bands: [i32; 5],
    pub auto: bool,
    #[serde(default)]
    pub light: bool,
    #[serde(default)]
    pub system_theme: bool,
    #[serde(default)]
    pub stream: usize,
    #[serde(default = "high")]
    pub download: usize,
    #[serde(default)]
    pub output: String,
    #[serde(default)]
    pub normalize: bool,
    #[serde(default = "limit")]
    pub limit: usize,
    #[serde(default = "enabled")]
    pub floating: bool,
    #[serde(default)]
    pub background: bool,
    #[serde(default = "full_volume")]
    volume: u8,
    #[serde(default)]
    muted: bool,
}
fn enabled() -> bool {
    true
}
fn high() -> usize {
    160
}
fn limit() -> usize {
    256
}
fn full_volume() -> u8 {
    100
}
const PRESETS: [(&str, [i32; 5]); 6] = [
    ("Ровно", [0; 5]),
    ("Бас", [5, 3, 0, -1, 1]),
    ("Голос", [-4, -2, 2, 4, 0]),
    ("Тепло", [2, 3, 1, -1, -3]),
    ("Детали", [-1, -2, 0, 2, 4]),
    ("Ночь", [-5, -2, 1, 0, -3]),
];
impl Sound {
    fn path() -> std::path::PathBuf {
        #[cfg(feature = "smoke")]
        let root = std::path::PathBuf::from(std::env::var_os("SIDEB_DATA").unwrap());
        #[cfg(not(feature = "smoke"))]
        let root = std::path::PathBuf::from(std::env::var_os("HOME").unwrap())
            .join("Library/Application Support/SideB");
        root.join("sound.json")
    }
    pub fn load() -> Self {
        let sound = fs::read(Self::path())
            .ok()
            .and_then(|b| serde_json::from_slice::<Self>(&b).ok())
            .filter(|s| {
                matches!(s.stream, 0 | 48 | 64 | 160)
                    && matches!(s.download, 48 | 64 | 160)
                    && matches!(s.limit, 64 | 256 | 1024)
                    && (1..=100).contains(&s.volume)
                    && (0..=2).contains(&s.transition)
                    && s.bands.iter().all(|n| (-9..=9).contains(n))
            })
            .unwrap_or(Self {
                transition: 1,
                bands: [0; 5],
                auto: false,
                light: false,
                system_theme: true,
                stream: 0,
                download: 160,
                output: String::new(),
                normalize: false,
                limit: limit(),
                floating: true,
                background: false,
                volume: full_volume(),
                muted: false,
            });
        unsafe { sb_eq(sound.bands.as_ptr()) }
        sound.apply_volume();
        sound
    }
    pub fn level(&self) -> u8 {
        if self.muted { 0 } else { self.volume }
    }
    fn apply_volume(&self) {
        unsafe { sb_volume(self.level().into()) }
    }
    pub fn toggle_mute(&mut self) {
        self.muted = !self.muted;
        self.apply_volume()
    }
    pub fn set_volume(&mut self, level: u8) {
        self.muted = level == 0;
        if !self.muted {
            self.volume = level.min(100)
        }
        self.apply_volume()
    }
    fn save(&self) -> std::io::Result<()> {
        let path = Self::path();
        let dir = path.parent().unwrap();
        fs::create_dir_all(dir)?;
        let file = tempfile::NamedTempFile::new_in(dir)?;
        serde_json::to_writer(file.as_file(), self)?;
        file.persist(path)?;
        Ok(())
    }
}
impl Desktop {
    pub fn apply_sound(&mut self, cx: &mut Context<Self>) {
        unsafe { sb_eq(self.sound.bands.as_ptr()) }
        self.save_sound(cx);
        self.plan();
    }
    pub fn save_sound(&mut self, cx: &mut Context<Self>) {
        if self.sound.save().is_err() {
            self.message = "Не удалось сохранить настройки звука"
        }
        cx.notify()
    }
    pub fn next_slot(&self) -> Option<usize> {
        let n = self.lib.queue.len();
        let c = self.lib.cursor;
        if c >= n {
            return None;
        }
        if self.lib.repeat == 2 {
            Some(c)
        } else if c + 1 < n {
            Some(c + 1)
        } else if self.lib.repeat == 1 {
            Some(0)
        } else {
            None
        }
    }
    pub fn plan(&self) {
        if self.pending_start {
            return;
        }
        let Some(s) = self.session.as_ref() else {
            return;
        };
        let Some(current) = self.current else { return };
        if self.sound.transition != 0
            && s.tracks[current].duration > 0.
            && s.tracks[current].duration - self.elapsed <= 14.
            && let Some(slot) = self.next_slot()
        {
            let i = self.lib.queue[slot];
            let url = CString::new(s.stream(i).as_str()).unwrap();
            unsafe {
                sb_plan(
                    url.as_ptr(),
                    s.tracks[i].duration,
                    i as i32,
                    self.sound.transition,
                )
            }
        } else {
            unsafe { sb_plan(std::ptr::null(), 0., -1, 0) }
        }
    }
    pub fn now_playing(&self) {
        #[cfg(not(feature = "smoke"))]
        if let Some(i) = self.current {
            let t = &self.session.as_ref().unwrap().tracks[i];
            let text = |v: &str| CString::new(v.replace('\0', "")).unwrap();
            let (name, artist, album) = (text(&t.title), text(&t.artist), text(&t.album));
            unsafe { sb_title(name.as_ptr(), artist.as_ptr(), album.as_ptr()) }
        }
    }
    pub fn poll_transport(&mut self, cx: &mut Context<Self>) {
        let advanced = unsafe { sb_advanced() };
        if let Ok(i) = usize::try_from(advanced) {
            self.feedback("finish", cx);
            self.lib.listened = 0.;
            self.lib.heard = false;
            let Some(slot) = self.next_slot() else {
                self.stop();
                cx.notify();
                return;
            };
            if self.lib.queue[slot] != i {
                self.advance(1, cx);
                return;
            }
            #[cfg(feature = "smoke")]
            {
                self.lib.advances += 1;
            }
            self.lib.cursor = slot;
            self.current = Some(i);
            self.metadata(i, cx);
            self.now_playing();
            self.rate = if self.session.as_ref().unwrap().stream(i).scheme() == "file" {
                0
            } else {
                unsafe { sb_rate() }
            };
            self.lib.attempted = None;
            if let Some(mode) = self.lib.radio
                && self.lib.queue.len() - slot <= 3
            {
                self.radio(mode, true, cx)
            }
            cx.notify()
        }
        match unsafe { sb_command() } {
            1 if self.status == 0 => unsafe { sb_toggle() },
            2 if self.status != 0 => unsafe { sb_toggle() },
            3 => unsafe { sb_toggle() },
            4 => self.step(1, cx),
            5 => self.step(-1, cx),
            _ => {}
        }
    }
    pub fn prefetch(&mut self, cx: &mut Context<Self>) {
        if !self.sound.auto
            || self.status != 2
            || self.sound.stream == 0 && self.rate > 0 && self.rate < 160
            || !self.lib.downloading.is_empty()
            || !unsafe { sb_ready() }
        {
            return;
        }
        let Some(current) = self.current else { return };
        let Some(slot) = self.next_slot() else { return };
        let i = self.lib.queue[slot];
        let s = self.session.as_ref().unwrap();
        if s.offline
            || s.api.local
            || s.tracks[i].mesh_version.is_some()
            || i == current
            || self.lib.attempted == Some(i)
            || s.files.contains_key(&s.tracks[i].id)
            || s.tracks[current].duration - self.elapsed < 16.
        {
            return;
        }
        self.lib.attempted = Some(i);
        self.fetch_file(i, true, cx)
    }
    pub fn sound_panel(
        &self,
        page: management::Page,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let (_, fg, muted, hover, accent) = self.palette();
        let pill = |id: (&'static str, usize), title: &'static str, on: bool| {
            div()
                .id(id)
                .rounded_lg()
                .px_3()
                .py_2()
                .text_sm()
                .cursor_pointer()
                .bg(rgb(if on { ORANGE } else { hover }))
                .text_color(rgb(if on { INK } else { fg }))
                .hover(|s| s.opacity(0.8))
                .when(!title.is_empty(), |el| el.child(title))
        };
        let panel = column().gap_3().pb_4().flex_shrink_0().child(
            div()
                .text_xl()
                .font_weight(FontWeight::SEMIBOLD)
                .child(page.name()),
        );
        let panel = if page == management::Page::General {
            let session = self.session.as_ref().unwrap();
            panel
                .child(
                    row().justify_between().child("Оформление").child(
                        row().gap_2().children(
                            ["Светлое", "Система", "Тёмное"]
                                .into_iter()
                                .enumerate()
                                .map(|(i, name)| {
                                    let selected = if self.sound.system_theme {
                                        i == 1
                                    } else {
                                        i == if self.light { 0 } else { 2 }
                                    };
                                    pill(("theme", i), name, selected).on_click(cx.listener(
                                        move |v, _, w, cx| {
                                            if !selected {
                                                v.sound.system_theme = i == 1;
                                                v.sound.light = i == 0;
                                                v.apply_theme(w, cx);
                                                v.save_sound(cx);
                                            }
                                        },
                                    ))
                                }),
                        ),
                    ),
                )
                .child(
                    row()
                        .justify_between()
                        .child("Мини-плеер поверх окон")
                        .child(
                            pill(
                                ("float", 0),
                                if self.sound.floating {
                                    "Да"
                                } else {
                                    "Нет"
                                },
                                self.sound.floating,
                            )
                            .on_click(cx.listener(|v, _, _, cx| {
                                v.sound.floating = !v.sound.floating;
                                v.save_sound(cx)
                            })),
                        ),
                )
                .when(self.session.as_ref().is_some_and(|s| s.api.local), |p| {
                    p.child(
                        row()
                            .justify_between()
                            .child("Оставлять SideB в фоне при закрытии окна")
                            .child(
                                pill(
                                    ("background", 0),
                                    if self.sound.background {
                                        "Да"
                                    } else {
                                        "Нет"
                                    },
                                    self.sound.background,
                                )
                                .on_click(cx.listener(
                                    |v, _, _, cx| {
                                        v.sound.background = !v.sound.background;
                                        v.save_sound(cx)
                                    },
                                )),
                            ),
                    )
                })
                .child(
                    row()
                        .justify_between()
                        .border_t_1()
                        .border_color(rgba(0x88888835))
                        .pt_4()
                        .child(
                            column().gap_1().child("Библиотека").child(
                                label(if session.api.local {
                                    "На этом Mac"
                                } else if session.offline {
                                    "Сервер SideB · офлайн"
                                } else {
                                    "Сервер SideB"
                                })
                                .text_color(rgb(muted)),
                            ),
                        )
                        .child(
                            pill(
                                ("exit", 0),
                                if session.api.local {
                                    "Сменить библиотеку"
                                } else {
                                    "Выйти из аккаунта"
                                },
                                false,
                            )
                            .on_click(cx.listener(|v, _, w, cx| v.logout(w, cx))),
                        ),
                )
        } else if page == management::Page::Storage {
            let used = self.cache_bytes();
            let mut limits = row().gap_2().items_center();
            for (n, title) in [(64, "64 МБ"), (256, "256 МБ"), (1024, "1 ГБ")] {
                limits = limits.child(pill(("limit", n), title, self.sound.limit == n).on_click(
                    cx.listener(move |v, _, _, cx| {
                        v.sound.limit = n;
                        v.trim_cache(n as u64 * 1024 * 1024);
                        v.save_sound(cx);
                        v.filter(cx)
                    }),
                ));
            }
            panel
                .child(
                    row()
                        .justify_between()
                        .child("Автокеш следующего трека")
                        .child(
                            pill(
                                ("autocache", 0),
                                if self.sound.auto {
                                    "Включён"
                                } else {
                                    "Выключен"
                                },
                                self.sound.auto,
                            )
                            .on_click(cx.listener(|v, _, _, cx| {
                                v.sound.auto = !v.sound.auto;
                                v.apply_sound(cx)
                            })),
                        ),
                )
                .child(
                    label("При хорошем соединении SideB заранее скачивает следующий трек.")
                        .text_color(rgb(muted)),
                )
                .child(
                    row()
                        .justify_between()
                        .child(format!("Кеш · {:.1} МБ", used as f64 / 1048576.))
                        .child(
                            pill(("clear", 0), "Очистить кеш", false).on_click(cx.listener(
                                |v, _, _, cx| {
                                    v.trim_cache(0);
                                    v.filter(cx)
                                },
                            )),
                        ),
                )
                .child(limits)
                .child(
                    label("В «Офлайн» можно закрепить его без повторной загрузки.")
                        .text_color(rgb(muted)),
                )
        } else {
            let mut modes = row().gap_2();
            for (i, name) in ["Обычный", "Без пауз", "Плавный · 5 с"]
                .into_iter()
                .enumerate()
            {
                modes = modes.child(
                    pill(("crossfade", i), name, self.sound.transition == i as i32).on_click(
                        cx.listener(move |v, _, _, cx| {
                            v.sound.transition = i as i32;
                            v.apply_sound(cx)
                        }),
                    ),
                );
            }
            let mut presets = row().gap_2().flex_wrap();
            for (i, (name, bands)) in PRESETS.into_iter().enumerate() {
                presets = presets.child(
                    pill(("preset", i), name, self.sound.bands == bands).on_click(cx.listener(
                        move |v, _, _, cx| {
                            v.sound.bands = bands;
                            v.apply_sound(cx)
                        },
                    )),
                );
            }
            let mut bands = row().gap_2();
            for (i, name) in ["60 Гц", "230 Гц", "910 Гц", "3,6 кГц", "12 кГц"]
                .into_iter()
                .enumerate()
            {
                let db = self.sound.bands[i];
                bands = bands.child(
                    column()
                        .flex_1()
                        .gap_2()
                        .items_center()
                        .p_3()
                        .rounded_xl()
                        .bg(rgb(hover))
                        .child(label(name).text_color(rgb(muted)))
                        .child(pill(("plus", i), "+", false).on_click(cx.listener(
                            move |v, _, _, cx| {
                                v.sound.bands[i] = (db + 1).min(9);
                                v.apply_sound(cx)
                            },
                        )))
                        .child(div().text_color(rgb(accent)).child(format!("{db:+} дБ")))
                        .child(pill(("minus", i), "−", false).on_click(cx.listener(
                            move |v, _, _, cx| {
                                v.sound.bands[i] = (db - 1).max(-9);
                                v.apply_sound(cx)
                            },
                        ))),
                );
            }
            let mut streaming = row()
                .gap_2()
                .items_center()
                .child(div().w(px(130.)).child("Стриминг"));
            let mut offline = row()
                .gap_2()
                .items_center()
                .child(div().w(px(130.)).child("Скачивание"));
            for (rate, title) in [(0, "Авто"), (160, "160"), (64, "64"), (48, "48")] {
                streaming = streaming.child(
                    pill(("stream", rate), title, self.sound.stream == rate).on_click(cx.listener(
                        move |v, _, _, cx| {
                            v.sound.stream = rate;
                            v.route_changed(cx)
                        },
                    )),
                );
                if rate > 0 {
                    offline = offline.child(
                        pill(("offline-rate", rate), title, self.sound.download == rate).on_click(
                            cx.listener(move |v, _, _, cx| {
                                v.sound.download = rate;
                                v.save_sound(cx)
                            }),
                        ),
                    );
                }
            }
            let mut devices = row().flex_wrap().gap_2();
            for (n, item) in self.outputs.iter().enumerate() {
                let uid = item.uid.clone();
                devices = devices.child(
                    pill(("device", n), "", uid == self.sound.output)
                        .child(item.name.clone())
                        .on_click(cx.listener(move |v, _, _, cx| {
                            v.sound.output = uid.clone();
                            v.route_changed(cx)
                        })),
                );
            }
            panel
                .child(row().justify_between().child("Выход звука").child(
                    pill(("refresh", 0), "Обновить", false).on_click(cx.listener(|v, _, _, cx| {
                        v.outputs = outputs();
                        cx.notify()
                    })),
                ))
                .child(devices)
                .when(
                    !self.outputs.iter().any(|o| o.uid == self.sound.output),
                    |p| {
                        p.child(
                            label("Выход недоступен. Используется системный.")
                                .text_color(rgb(muted)),
                        )
                    },
                )
                .child("Качество Opus · кбит/с")
                .child(streaming)
                .child(offline)
                .child(
                    label("Авто снижает битрейт со 160 до 64 и 48 при медленной загрузке.")
                        .text_color(rgb(muted)),
                )
                .child(
                    row()
                        .justify_between()
                        .child("Нормализация ReplayGain")
                        .child(
                            pill(
                                ("gain", 0),
                                if self.sound.normalize {
                                    "Включена"
                                } else {
                                    "Выключена"
                                },
                                self.sound.normalize,
                            )
                            .on_click(cx.listener(|v, _, _, cx| {
                                v.sound.normalize = !v.sound.normalize;
                                v.normalize(cx);
                                v.save_sound(cx)
                            })),
                        ),
                )
                .child("Переходы между треками")
                .child(modes)
                .child("Эквалайзер")
                .child(presets)
                .child(bands)
        };
        column()
            .id(("sound-scroll", page as usize))
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .child(panel)
    }
}

#[::core::prelude::v1::test]
fn existing_settings_keep_full_volume() {
    let sound: Sound =
        serde_json::from_str(r#"{"transition":2,"bands":[5,3,0,-1,1],"auto":true}"#).unwrap();
    assert_eq!(sound.level(), 100);
    assert_eq!(sound.transition, 2);
}

#[derive(Deserialize)]
pub struct Output {
    uid: String,
    name: String,
}
pub fn outputs() -> Vec<Output> {
    let mut items = vec![Output {
        uid: String::new(),
        name: "Системный".into(),
    }];
    unsafe {
        let ptr = sb_outputs();
        if !ptr.is_null() {
            let data = std::ffi::CStr::from_ptr(ptr).to_bytes();
            items.extend(serde_json::from_slice::<Vec<Output>>(data).unwrap_or_default());
            sb_free_outputs(ptr);
        }
    }
    items
}
impl Desktop {
    pub fn route(&self) {
        let device = self
            .outputs
            .iter()
            .find(|o| o.uid == self.sound.output)
            .map_or("", |o| &o.uid);
        let uid = CString::new(device).unwrap_or_default();
        unsafe { sb_route(uid.as_ptr(), self.sound.stream as i32) }
    }
    fn route_changed(&mut self, cx: &mut Context<Self>) {
        self.save_sound(cx);
        self.route();
        if let Some(i) = self.current
            && !self.pending_start
        {
            if self.status == 0 {
                unsafe { sb_stop() }
                self.pending_start = true;
            } else {
                self.start_at(i, self.elapsed, cx)
            }
        }
    }
    pub fn normalize(&mut self, cx: &mut Context<Self>) {
        unsafe { sb_normalize(0., 1.) }
        if !self.sound.normalize || self.pending_start {
            return;
        }
        let (Some(s), Some(i)) = (&self.session, self.current) else {
            return;
        };
        let stamp = (self.epoch, self.lib.generation);
        let api = s.api.clone();
        let id = s.tracks[i].id.clone();
        let file = s.files.get(&id).cloned();
        let offline = s.offline;
        let job = cx.background_spawn(async move {
            file.as_ref()
                .and_then(|p| storage::resource(p, "gain"))
                .and_then(|b| serde_json::from_slice::<api::Gain>(&b).ok())
                .or_else(|| if offline { None } else { api.gain(&id) })
        });
        cx.spawn(async move |view, cx| {
            let level = job.await;
            _ = view.update(cx, |v, _| {
                if stamp == (v.epoch, v.lib.generation)
                    && v.sound.normalize
                    && let Some(level) = level
                {
                    unsafe { sb_normalize(level.db, level.peak) }
                }
            });
        })
        .detach()
    }
}
