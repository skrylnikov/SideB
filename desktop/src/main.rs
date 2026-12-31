mod actions;
mod api;
mod icons;
mod listening;
mod local;
mod management;
mod radio;
mod resume;
mod shortcuts;
#[cfg(feature = "smoke")]
mod smoke;
mod sound;
mod storage;
mod updates;
mod vinyl;
use api::Session;
use gpui_kit::{
    component::{
        Theme, ThemeMode,
        input::{Input, InputEvent, InputState},
    },
    prelude::*,
    *,
};
use std::{
    ffi::{CString, c_char},
    time::Duration,
};

unsafe extern "C" {
    fn sb_start(url: *const c_char, token: *const c_char, duration: f64, position: f64);
    fn sb_float(on: bool);
    fn sb_rate() -> i32;
    fn sb_stop();
    fn sb_reduce_motion() -> bool;
    fn sb_status() -> i32;
    fn sb_toggle();
    fn sb_time() -> f64;
    fn sb_seek(position: f64);
}
const INK: u32 = 0x171715;
const CARD: u32 = 0x232320;
const ORANGE: u32 = 0xff7447;
const MUTED: u32 = 0xb6b5aa;
fn heading() -> Div {
    div()
        .font_family("Manrope")
        .font_weight(FontWeight::EXTRA_BOLD)
}
fn row() -> Div {
    div().flex().items_center()
}
fn column() -> Div {
    div().flex().flex_col()
}
fn clock(s: f64) -> String {
    let s = s as usize;
    format!("{}:{:02}", s / 60, s % 60)
}
fn duration_label(seconds: f64) -> String {
    if seconds > 0. {
        clock(seconds)
    } else {
        "—".into()
    }
}
fn label(text: impl Into<SharedString>) -> Div {
    div().text_sm().text_color(rgb(MUTED)).child(text.into())
}
mod browser;
mod deck;
mod library;
use library::{Library, Tab};
struct Desktop {
    epoch: usize,
    light: bool,
    sound: sound::Sound,
    outputs: Vec<sound::Output>,
    floating: bool,
    drag: Option<deck::Drag>,
    wave_hover: Option<f32>,
    backwards: bool,
    full_size: Size<Pixels>,
    spin: Entity<vinyl::Spin>,
    lib: Library,
    manager: management::Manager,
    query: Entity<InputState>,
    secret: Entity<InputState>,
    address: Entity<InputState>,
    password: Entity<InputState>,
    search: Entity<InputState>,
    list_name: Entity<InputState>,
    busy: bool,
    message: &'static str,
    session: Option<Session>,
    visible: Vec<usize>,
    current: Option<usize>,
    status: i32,
    rate: i32,
    elapsed: f64,
    pending_start: bool,
}
impl Desktop {
    fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let address =
            cx.new(|cx| InputState::new(window, cx).placeholder("https://music.example.org"));
        let password = cx.new(|cx| {
            InputState::new(window, cx)
                .masked(true)
                .placeholder("Пароль владельца")
        });
        let search =
            cx.new(|cx| InputState::new(window, cx).placeholder("Название, артист или альбом"));
        cx.subscribe_in(&search, window, |this, _, event, w, cx| match event {
            InputEvent::Change => this.filter(cx),
            InputEvent::PressEnter { .. } => this.search_everywhere(w, cx),
            _ => {}
        })
        .detach();
        cx.subscribe_in(&password, window, |this, _, event, window, cx| {
            if matches!(event, InputEvent::PressEnter { .. }) {
                this.login(window, cx)
            }
        })
        .detach();
        let query =
            cx.new(|cx| InputState::new(window, cx).placeholder("Исполнитель, альбом или трек"));
        cx.subscribe_in(&query, window, |v, _, event, w, cx| match event {
            InputEvent::PressEnter { .. } => v.submit_search(w, cx),
            InputEvent::Change => {
                v.clear_old_search(cx);
                v.manager.offset = 0;
                cx.notify()
            }
            _ => {}
        })
        .detach();
        Self::register_keys(cx);
        let handle = window.window_handle();
        let target = cx.weak_entity();
        App::on_action(cx, move |_: &OpenSettings, cx| {
            let target = target.clone();
            cx.defer(move |cx| {
                _ = cx.update_window(handle, |_, w, cx| {
                    _ = target.update(cx, |v, cx| v.settings(w, cx));
                });
            });
        });
        let view = cx.weak_entity();
        window.on_window_should_close(cx, move |_, cx| {
            if view.upgrade().is_some_and(|v| {
                let app = v.read(cx);
                app.sound.background && app.session.as_ref().is_some_and(|s| s.api.local)
            }) {
                cx.hide();
                false
            } else {
                true
            }
        });
        cx.on_release(|v, _| {
            let _ = v.save_queue_state();
        })
        .detach();
        cx.on_app_quit(|v, _| {
            let _ = v.save_queue_state();
            async {}
        })
        .detach();
        cx.spawn(async move |this, cx| {
            let mut last_save = std::time::Instant::now();
            let mut last_retry = last_save;
            loop {
                cx.background_executor()
                    .timer(Duration::from_millis(300))
                    .await;
                if this
                    .update(cx, |this, cx| {
                        this.tick(cx);
                        this.poll_management(cx);
                        if last_retry.elapsed() >= Duration::from_secs(30) {
                            last_retry = std::time::Instant::now();
                            if let Some(s) = this.session.as_ref().filter(|s| !s.offline) {
                                let api = s.api.clone();
                                cx.background_spawn(async move { storage::flush_events(&api) })
                                    .detach();
                            }
                        }
                        if last_save.elapsed() >= Duration::from_secs(5) {
                            if this.status == 2 && this.save_queue_state().is_err() {
                                this.message = "Не удалось сохранить очередь";
                            }
                            last_save = std::time::Instant::now();
                        }
                    })
                    .is_err()
                {
                    break;
                }
            }
        })
        .detach();

        let sound = sound::Sound::load();
        let light = if sound.system_theme {
            Self::system_light(window)
        } else {
            sound.light
        };
        cx.observe_window_appearance(window, |v, w, cx| {
            if v.sound.system_theme {
                v.apply_theme(w, cx);
            }
        })
        .detach();
        if light {
            Theme::change(ThemeMode::Light, Some(window), cx)
        }
        Self {
            epoch: 0,
            drag: None,
            wave_hover: None,
            backwards: false,
            full_size: size(px(1160.), px(760.)),
            light,
            sound,
            outputs: sound::outputs(),
            floating: false,
            spin: cx.new(|_| vinyl::Spin::default()),
            lib: Library::default(),
            query,
            secret: cx.new(|cx| {
                InputState::new(window, cx)
                    .masked(true)
                    .placeholder("Cookie RuTracker")
            }),
            manager: Default::default(),
            address,
            password,
            search,
            list_name: cx.new(|cx| InputState::new(window, cx).placeholder("Название плейлиста")),
            busy: false,
            message: "",
            session: None,
            visible: vec![],
            current: None,
            status: 0,
            rate: 160,
            elapsed: 0.,
            pending_start: false,
        }
    }
    fn login(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.busy || self.session.is_some() {
            return;
        }
        let address = self.address.read(cx).value().to_string();
        let password = self.password.read(cx).value().to_string();
        self.password
            .update(cx, |field, cx| field.set_value("", window, cx));
        self.connect(address, password, cx);
    }
    fn connect(&mut self, address: String, password: String, cx: &mut Context<Self>) {
        self.busy = true;
        self.message = "";
        cx.notify();
        let job = cx.background_spawn(async move {
            let mut s = Session::login(&address, &password)?;
            if !storage::remember(&s.api) {
                s.warning = "Не удалось сохранить сессию в Связке ключей"
            }
            Ok(s)
        });
        self.receive(job, cx);
    }
    fn restore(&mut self, cx: &mut Context<Self>) {
        if local::active() {
            return self.local(false, cx);
        }
        self.busy = true;
        self.message = "Читаем сессию из Связки ключей…";
        let credentials = cx.background_spawn(async { storage::saved() });
        cx.spawn(async move |view, cx| {
            let saved = credentials.await;
            _ = view.update(cx, |v, cx| {
                if let Some((address, token)) = saved {
                    v.message = "Загружаем медиатеку…";
                    let job = cx.background_spawn(async move { Session::resume(&address, token) });
                    v.receive(job, cx);
                } else {
                    v.busy = false;
                    v.message = "";
                }
                cx.notify()
            });
        })
        .detach();
    }
    fn receive(&mut self, job: Task<Result<Session, &'static str>>, cx: &mut Context<Self>) {
        cx.spawn(async move |this, cx| {
            let result = job.await;
            _ = this.update(cx, |this, cx| {
                this.busy = false;
                match result {
                    Ok(session) => {
                        this.message = session.warning;
                        if session.offline {
                            this.lib.tab = Tab::Downloads
                        }
                        this.session = Some(session);
                        this.await_scan(cx);
                        this.restore_queue(cx);
                        this.filter(cx);
                        if !this.session.as_ref().unwrap().offline {
                            this.open_page(management::Page::Home, cx);
                        }
                    }
                    Err(message) => this.message = message,
                }
                cx.notify()
            });
        })
        .detach();
    }
    fn play(&mut self, i: usize, cx: &mut Context<Self>) {
        self.start_at(i, 0., cx)
    }
    fn start_at(&mut self, i: usize, position: f64, cx: &mut Context<Self>) {
        let Some(session) = &self.session else { return };
        if i >= session.tracks.len() {
            return;
        }
        self.route();
        let url = CString::new(session.stream(i).as_str()).unwrap();
        let token = CString::new(session.api.token.as_str()).unwrap();
        unsafe {
            sb_start(
                url.as_ptr(),
                token.as_ptr(),
                session.tracks[i].duration,
                position,
            )
        }
        self.pending_start = false;
        self.current = Some(i);
        self.lib.attempted = None;
        self.now_playing();
        self.metadata(i, cx);
        self.rate = if url.as_bytes().starts_with(b"file:") {
            0
        } else {
            unsafe { sb_rate() }
        };
        self.status = 1;
        self.lib.listened = 0.;
        self.lib.heard = false;
        self.elapsed = position;
        self.message = "";
        cx.notify()
    }
    fn stop(&mut self) {
        self.cancel_seek();
        self.pending_start = false;
        unsafe { sb_stop() }
        self.lib.cover = None;
        self.lib.wave.clear();
        self.lib.generation += 1;
        self.current = None;
        self.elapsed = 0.;
        self.status = 0;
    }
    fn tick(&mut self, cx: &mut Context<Self>) {
        if self.pending_start || self.current.is_none() {
            return;
        }
        self.poll_transport(cx);
        if self.current.is_none() {
            return;
        }
        let status = unsafe { sb_status() };
        let elapsed = unsafe { sb_time() };
        if self.rate > 0 && self.rate != unsafe { sb_rate() } {
            self.rate = unsafe { sb_rate() };
            cx.notify()
        }
        if self.status == 2 && elapsed > self.elapsed && elapsed - self.elapsed < 1. {
            self.lib.listened += elapsed - self.elapsed;
            if !self.lib.heard {
                self.feedback("heard", cx);
            }
        }
        if status == 3 {
            self.feedback("finish", cx);
            if self.lib.repeat == 2 {
                self.play(self.current.unwrap(), cx)
            } else {
                self.advance(1, cx)
            }
        } else if status < 0 {
            self.stop();
            self.message = "Не удалось воспроизвести трек";
            cx.notify()
        } else if self.status != status || self.elapsed != elapsed {
            self.status = status;
            self.elapsed = elapsed;
            cx.notify()
        }
        self.plan();
        self.prefetch(cx);
    }
    fn button(id: &'static str, text: &'static str, primary: bool) -> Stateful<Div> {
        row()
            .id(id)
            .justify_center()
            .px_4()
            .h(px(42.))
            .rounded_full()
            .cursor_pointer()
            .bg(rgb(if primary { ORANGE } else { 0x33363d }))
            .text_color(rgb(if primary { INK } else { 0xffffff }))
            .hover(|s| s.bg(rgb(if primary { 0xff9975 } else { 0x484b52 })))
            .child(text)
    }
}
impl Render for Desktop {
    fn render(&mut self, win: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.spin.update(cx, |spin, cx| {
            spin.set_playing(self.status == 2);
            if self.current.is_none() && spin.ready() {
                spin.clear(cx)
            }
        });
        let viewport = win.viewport_size();
        let compact = Self::compact(viewport);
        let floating =
            compact && self.session.is_some() && self.sound.floating && !win.is_fullscreen();
        if self.floating != floating {
            unsafe { sb_float(floating) }
            self.floating = floating;
        }
        if !compact {
            self.full_size = viewport;
        }
        let (bg, fg, muted, _, _) = self.palette();
        let base = row()
            .on_mouse_move(cx.listener(|v, e: &MouseMoveEvent, _, cx| {
                if e.pressed_button == Some(MouseButton::Left) {
                    v.update_drag(e.position.x, e.modifiers.shift, cx)
                }
            }))
            .on_mouse_up(MouseButton::Left, cx.listener(Self::finish_drag))
            .on_mouse_up_out(MouseButton::Left, cx.listener(Self::finish_drag))
            .size_full()
            .bg(rgb(bg))
            .text_color(rgb(fg))
            .when(!compact && self.session.is_none(), |v| {
                v.child(self.turntable(cx))
            });
        if self.session.is_none() {
            return base.child(
                row().flex_1().justify_center().child(
                    column()
                        .gap_4()
                        .w(px(340.))
                        .child(heading().text_3xl().child("SideB"))
                        .child(
                            Self::button("local", "На этом Mac", true)
                                .on_click(cx.listener(|v, _, _, cx| v.local(false, cx))),
                        )
                        .child(
                            Self::button("folders", "Добавить папки и открыть", false)
                                .on_click(cx.listener(|v, _, _, cx| v.local(true, cx))),
                        )
                        .child(label("Подключиться к серверу").text_color(rgb(muted)))
                        .child(Input::new(&self.address))
                        .child(label("Пароль").text_color(rgb(muted)))
                        .child(Input::new(&self.password))
                        .child(
                            Self::button(
                                "login",
                                if self.busy {
                                    "Подключение…"
                                } else {
                                    "Подключиться"
                                },
                                true,
                            )
                            .on_click(cx.listener(|this, _, window, cx| this.login(window, cx))),
                        )
                        .child(div().text_sm().text_color(rgb(muted)).child(self.message)),
                ),
            );
        }
        if compact {
            return base.child(self.deck(true, cx));
        }
        base.flex_col()
            .child(
                row()
                    .w_full()
                    .flex_1()
                    .min_h_0()
                    .when(self.manager.page != Some(management::Page::Player), |r| {
                        r.child(self.sidebar(win, cx))
                    })
                    .child(self.browser(win, cx).relative().with_animation(
                        ("open-page", self.lib.catalog_request),
                        Animation::new(Duration::from_millis(220)),
                        |v, t| {
                            let n = if unsafe { sb_reduce_motion() } {
                                0.
                            } else {
                                (1. - t).powi(3)
                            };
                            v.top(px(9. * n)).opacity(1. - n * 0.65)
                        },
                    )),
            )
            .child(self.deck(false, cx))
    }
}
gpui_kit::actions!(sideb, [Quit, OpenSettings, CheckUpdates]);
fn main() {
    gpui_kit::application()
        .with_assets(icons::AppAssets)
        .run(|cx| {
            gpui_kit::init(cx);
            if let Err(e) =
                cx.text_system()
                    .add_fonts(vec![std::borrow::Cow::Borrowed(include_bytes!(
                        "../../web/public/brand/Manrope-ExtraBold.ttf"
                    ))])
            {
                eprintln!("Manrope: {e}");
            }
            Theme::change(ThemeMode::Dark, None, cx);
            cx.bind_keys([
                KeyBinding::new("cmd-q", Quit, None),
                KeyBinding::new("cmd-,", OpenSettings, None),
            ]);
            let mut items = Vec::new();
            if let Some(updater) = updates::start() {
                items.push(MenuItem::action("Проверить обновления…", CheckUpdates));
                cx.on_action(move |_: &CheckUpdates, _| updates::check(&updater));
            }
            items.extend([
                MenuItem::action("Настройки…", OpenSettings),
                MenuItem::separator(),
                MenuItem::action("Завершить SideB", Quit),
            ]);
            cx.set_menus([Menu::new("SideB").items(items)]);
            cx.on_action(|_: &Quit, cx| cx.quit());
            cx.on_window_closed(|cx, _| {
                if cx.windows().is_empty() {
                    cx.quit()
                }
            })
            .detach();
            let options = WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(Bounds::centered(
                    None,
                    size(px(1160.), px(760.)),
                    cx,
                ))),
                window_min_size: Some(size(px(360.), px(288.))),
                titlebar: Some(TitlebarOptions {
                    title: Some(concat!("SideB · ", env!("CARGO_PKG_VERSION")).into()),
                    ..Default::default()
                }),
                ..Default::default()
            };
            gpui_kit::open_window(options, cx, |window, cx| {
                cx.new(|cx| {
                    let mut app = Desktop::new(window, cx);
                    #[cfg(not(feature = "smoke"))]
                    app.restore(cx);
                    #[cfg(feature = "smoke")]
                    smoke::run(&mut app, window, cx);
                    app
                })
            })
            .detach_and_log_err(cx);
            cx.activate(true);
        });
}
