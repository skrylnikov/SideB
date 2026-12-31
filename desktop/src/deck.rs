use super::*;
use gpui_kit::{
    assets::IconName as Glyph,
    component::{Icon, Sizable, button::Button, button::ButtonVariants},
};
pub fn icon(g: Glyph, color: u32) -> Icon {
    Icon::new(g).with_size(px(18.)).text_color(rgb(color))
}
pub fn tool(id: impl Into<ElementId>, g: Glyph, tip: &'static str, color: u32) -> Button {
    Button::new(id)
        .ghost()
        .rounded_full()
        .icon(icon(g, color))
        .tooltip(tip)
}
fn record(
    cx: &mut Context<Desktop>,
    motion: (usize, bool),
    liked: bool,
    active: bool,
    spin: Entity<vinyl::Spin>,
    progress: f32,
    cover: Option<std::sync::Arc<Image>>,
) -> Div {
    let (a, b, rim) = if liked {
        (0x9c392d, 0x431d29, 0xc55d41)
    } else {
        (0x393a42, 0x0b0c0f, 0x50515a)
    };
    let mut disc = row()
        .relative()
        .justify_center()
        .size(px(270.))
        .rounded_full()
        .shadow_lg()
        .bg(linear_gradient(
            132.,
            linear_color_stop(rgb(a), 0.),
            linear_color_stop(rgb(b), 1.),
        ));
    for i in 0..34 {
        let d = 268. - i as f32 * 4.6;
        disc = disc.child(
            div()
                .absolute()
                .size(px(d))
                .rounded_full()
                .border_1()
                .border_color(rgb(if i % 6 == 0 { rim } else { b })),
        );
    }
    let center = row()
        .justify_center()
        .size(px(104.))
        .rounded_full()
        .overflow_hidden()
        .bg(rgb(ORANGE))
        .when_some(cover.filter(|_| !spin.read(cx).ready()), |v, c| {
            v.child(
                img(c)
                    .size_full()
                    .rounded_full()
                    .object_fit(ObjectFit::Cover),
            )
        });
    disc = disc.child(center).child(spin);
    disc = disc.child(
        div()
            .absolute()
            .size(px(12.))
            .rounded_full()
            .bg(rgb(INK))
            .border_1()
            .border_color(rgb(0xcccccc)),
    );
    let angle = if active {
        0.09 + progress * 0.29
    } else {
        -0.025
    };
    let arm = canvas(
        |_, _, _| (),
        move |bounds, _, win, _| {
            let p = |x: f32, y: f32| bounds.origin + point(px(x), px(y));
            let end = p(274. - angle.sin() * 151., 29. + angle.cos() * 151.);
            let tip = end + point(px(-17.), px(17.));
            let line = |win: &mut Window, start, finish, width, color| {
                let mut path = PathBuilder::stroke(px(width));
                path.move_to(start);
                path.line_to(finish);
                if let Ok(path) = path.build() {
                    win.paint_path(path, rgb(color))
                }
            };
            line(win, p(274., 29.), end, 9., 0x38393d);
            line(win, p(274., 29.), end, 5., 0xdad7d0);
            line(win, end, tip, 6., 0xbab9b8);
            line(win, tip, tip + point(px(-11.), px(11.)), 12., ORANGE);
            for (d, c) in [
                (34., 0x101115),
                (28., 0xaaa9a8),
                (20., 0x585960),
                (6., 0xe9e5db),
            ] {
                win.paint_quad(
                    fill(
                        Bounds::new(p(274. - d / 2., 29. - d / 2.), size(px(d), px(d))),
                        rgb(c),
                    )
                    .corner_radii(px(d / 2.)),
                );
            }
        },
    )
    .absolute()
    .size_full();
    row()
        .relative()
        .justify_center()
        .w(px(300.))
        .h(px(284.))
        .child(disc.with_animation(
            ("load-disc", motion.0),
            Animation::new(Duration::from_millis(280)),
            move |disc, t| {
                let distance = if motion.1 { -64. } else { 64. };
                let remaining = if active && !unsafe { sb_reduce_motion() } {
                    (1. - t).powi(3)
                } else {
                    0.
                };
                disc.left(px(distance * remaining)).opacity(1. - remaining)
            },
        ))
        .child(arm)
        .when(active, |r| {
            r.child(
                div()
                    .absolute()
                    .size(px(270.))
                    .rounded_full()
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(|v, e: &MouseDownEvent, _, _| {
                            v.drag = Some(Drag {
                                fine: false,
                                control: Control::Disc(e.position.y),
                                start: e.position.x,
                                span: px(1.),
                                value: 0.,
                            });
                        }),
                    ),
            )
        })
        .when(active, |r| {
            r.child(
                div()
                    .absolute()
                    .left(px(235. - angle.sin() * 151.))
                    .top(px(35. + angle.cos() * 151.))
                    .size(px(34.))
                    .cursor_pointer()
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |v, e: &MouseDownEvent, _, cx| {
                            cx.stop_propagation();
                            let span = px(-42.);
                            v.drag = Some(Drag {
                                fine: false,
                                control: Control::Needle,
                                start: e.position.x,
                                span,
                                value: progress,
                            });
                            cx.notify()
                        }),
                    ),
            )
        })
}
impl Desktop {
    pub fn wave_button(&self, cx: &mut Context<Self>) -> Div {
        let mode = self.lib.radio.unwrap_or(0);
        row()
            .rounded_full()
            .bg(rgb(ORANGE))
            .text_color(rgb(INK))
            .overflow_hidden()
            .child(
                row()
                    .id("radio")
                    .rounded_l_full()
                    .h(px(38.))
                    .pl_3()
                    .pr_2()
                    .gap_2()
                    .cursor_pointer()
                    .hover(|s| s.bg(rgb(0xff9a70)))
                    .child(icon(Glyph::Radio, INK))
                    .child(div().text_sm().font_weight(FontWeight::SEMIBOLD).child(
                        if self.lib.mixing {
                            "Подбираем…"
                        } else {
                            "Моя волна"
                        },
                    ))
                    .on_click(cx.listener(move |v, _, _, cx| v.radio(mode, false, cx))),
            )
            .child(div().h(px(18.)).w(px(1.)).bg(rgb(0xc85839)))
            .child(
                row()
                    .id("modes")
                    .rounded_r_full()
                    .justify_center()
                    .size(px(38.))
                    .cursor_pointer()
                    .hover(|s| s.bg(rgb(0xff9a70)))
                    .child(icon(Glyph::ChevronRight, INK))
                    .on_click(
                        cx.listener(|v, _, w, cx| v.show_page(management::Page::Player, w, cx)),
                    ),
            )
    }
    fn wave_menu(&self, cx: &mut Context<Self>) -> Div {
        let (bg, _, muted, hover, accent) = self.palette();
        let mut menu = column()
            .w(px(290.))
            .h(px(284.))
            .justify_center()
            .gap_1()
            .px_2()
            .bg(rgb(bg))
            .rounded_2xl();
        for (i, title) in radio::MODES.iter().enumerate() {
            let active = self.lib.radio == Some(i);
            menu = menu.child(
                row()
                    .id(("mode", i))
                    .px_3()
                    .h(px(34.))
                    .gap_3()
                    .rounded_lg()
                    .cursor_pointer()
                    .hover(|s| s.bg(rgb(hover)))
                    .child(icon(
                        if active {
                            Glyph::AudioLines
                        } else {
                            Glyph::Play
                        },
                        if active { accent } else { muted },
                    ))
                    .when(active, |r| {
                        r.text_color(rgb(accent)).font_weight(FontWeight::SEMIBOLD)
                    })
                    .child(*title)
                    .on_click(cx.listener(move |v, _, _, cx| v.radio(i, false, cx))),
            )
        }
        let mut balance = row()
            .gap_1()
            .px_2()
            .child(label("Новые, %").text_color(rgb(muted)));
        for (i, ratio) in [None, Some(0), Some(25), Some(50), Some(75), Some(100)]
            .into_iter()
            .enumerate()
        {
            balance = balance.child(
                div()
                    .id(("discover", i))
                    .px_1()
                    .cursor_pointer()
                    .text_color(rgb(if self.lib.discovery == ratio {
                        accent
                    } else {
                        muted
                    }))
                    .child(ratio.map_or("Авто".into(), |n| n.to_string()))
                    .on_click(cx.listener(move |v, _, _, cx| {
                        v.lib.discovery = ratio;
                        cx.notify()
                    })),
            );
        }
        menu.child(balance.text_xs()).child(
            row()
                .id("mesh-wave")
                .px_3()
                .h(px(32.))
                .rounded_lg()
                .cursor_pointer()
                .hover(|s| s.bg(rgb(hover)))
                .text_sm()
                .child(if self.lib.mesh_radio {
                    "✓ Искать также в SiftMesh"
                } else {
                    "Искать также в SiftMesh"
                })
                .on_click(cx.listener(|v, _, _, cx| {
                    v.lib.mesh_radio = !v.lib.mesh_radio;
                    cx.notify()
                })),
        )
    }
    pub fn compact(viewport: Size<Pixels>) -> bool {
        viewport.width < px(1060.) || viewport.height < px(666.)
    }
    pub fn toggle_mini(&self, w: &mut Window, cx: &mut Context<Self>) {
        w.blur(cx);
        w.resize(if Self::compact(w.viewport_size()) {
            self.full_size
        } else {
            size(px(360.), px(288.))
        });
    }
    fn track_info(&self, large: bool, cx: &mut Context<Self>) -> Div {
        let track = self
            .current
            .map(|i| &self.session.as_ref().unwrap().tracks[i]);
        let (_, fg, muted, _, accent) = self.palette();
        let label = |text: String| label(text).text_color(rgb(muted));
        let mut info = column()
            .justify_center()
            .flex_1()
            .min_w_0()
            .when(large, |v| v.items_center().gap_1())
            .when(!large, |v| v.text_sm());
        if let Some(t) = track {
            let artist = t.credits()[0].0.clone();
            let album = t.album_key();
            info = info
                .child(
                    div()
                        .w_full()
                        .truncate()
                        .font_weight(FontWeight::SEMIBOLD)
                        .when(large, |v| {
                            v.font_family("Manrope")
                                .font_weight(FontWeight::EXTRA_BOLD)
                                .text_3xl()
                                .text_center()
                        })
                        .child(t.title.clone()),
                )
                .child(
                    div()
                        .id(("artist", usize::from(large)))
                        .text_color(rgb(accent))
                        .max_w_full()
                        .hover(|r| r.text_color(rgb(fg)))
                        .truncate()
                        .cursor_pointer()
                        .child(t.artist.clone())
                        .on_click(cx.listener(move |v, _, w, cx| {
                            v.navigate(Tab::Artists, Some(artist.clone()), w, cx)
                        })),
                )
                .child(
                    label(t.album.clone())
                        .id(("album", usize::from(large)))
                        .max_w_full()
                        .truncate()
                        .cursor_pointer()
                        .hover(|s| s.text_color(rgb(accent)))
                        .on_click(cx.listener(move |v, _, w, cx| {
                            v.navigate(Tab::Albums, Some(album.clone()), w, cx)
                        })),
                );
        } else {
            info = info.child("Выберите трек")
        }
        info
    }
    fn position(&self, duration: f64) -> (Option<&Drag>, f64, f32) {
        let preview = self
            .drag
            .as_ref()
            .filter(|d| matches!(d.control, Control::Needle | Control::Seek));
        let elapsed = preview.map_or(self.elapsed, |d| duration * f64::from(d.value));
        let fraction = (elapsed / duration.max(1.)).clamp(0., 1.) as f32;
        (preview, elapsed, fraction)
    }
    pub fn home_record(&self, cx: &mut Context<Self>) -> Div {
        let track = self
            .current
            .map(|i| &self.session.as_ref().unwrap().tracks[i]);
        let duration = track.map_or(0., |t| t.duration);
        let (_, _, fraction) = self.position(duration);
        let liked = track.is_some_and(|t| self.session.as_ref().unwrap().liked(t));
        record(
            cx,
            (self.lib.generation, self.backwards),
            liked,
            track.is_some(),
            self.spin.clone(),
            fraction,
            self.lib.cover.clone(),
        )
    }
    pub fn turntable(&self, cx: &mut Context<Self>) -> Div {
        let track = self
            .current
            .and_then(|i| self.session.as_ref()?.tracks.get(i));
        let liked = track.is_some_and(|t| self.session.as_ref().unwrap().liked(t));
        let disc = self.home_record(cx);
        let (bg, fg, _, _, _) = self.palette();
        let hue = track
            .and_then(|t| t.cover_hue)
            .unwrap_or(if liked { 12. } else { 224. })
            / 360.;
        let tint = hsla(
            hue,
            if self.light { 0.52 } else { 0.36 },
            if self.light { 0.89 } else { 0.215 },
            1.,
        );
        let deck = row()
            .justify_center()
            .text_color(rgb(fg))
            .bg(linear_gradient(
                155.,
                linear_color_stop(tint, 0.),
                linear_color_stop(rgb(bg), 1.),
            ));
        if self.session.is_none() {
            return deck.w(px(360.)).h_full().child(
                column()
                    .items_center()
                    .gap_4()
                    .child(disc)
                    .child("Вся ваша музыка в одном месте"),
            );
        }
        let mut tabs = row().gap_4();
        let (_, _, muted, _, accent) = self.palette();
        for (i, name) in ["Моя волна", "Очередь", "Текст"].into_iter().enumerate()
        {
            let selected = self.manager.player_panel == i;
            tabs = tabs.child(
                div()
                    .id(("player-tab", i))
                    .cursor_pointer()
                    .pb_2()
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(rgb(if selected { accent } else { muted }))
                    .when(selected, |r| r.border_b_2().border_color(rgb(ORANGE)))
                    .child(name)
                    .on_click(cx.listener(move |v, _, _, cx| {
                        v.manager.player_panel = i;
                        cx.notify()
                    })),
            );
        }
        let content = match self.manager.player_panel {
            1 => self.upcoming(cx),
            2 => self.lyric_panel(cx),
            _ => self.wave_menu(cx),
        };
        let mut sleeve = row()
            .relative()
            .w(px(455.))
            .h(px(284.))
            .justify_end()
            .child(disc);
        if let Some(cover) = self.lib.cover.clone() {
            sleeve = sleeve.child(
                div()
                    .absolute()
                    .left_0()
                    .size(px(284.))
                    .rounded_lg()
                    .overflow_hidden()
                    .shadow_lg()
                    .child(img(cover).size_full().object_fit(ObjectFit::Cover)),
            );
        } else {
            sleeve = sleeve.justify_center();
        }
        deck.flex_1()
            .rounded_xl()
            .gap_8()
            .child(
                column()
                    .items_center()
                    .gap_4()
                    .w(px(455.))
                    .child(sleeve)
                    .child(self.track_info(true, cx).w_full().flex_none()),
            )
            .child(column().w(px(310.)).gap_4().child(tabs).child(content))
    }

    fn upcoming(&self, cx: &mut Context<Self>) -> Div {
        let s = self.session.as_ref().unwrap();
        let panel = column().gap_2().h(px(284.)).child(
            Self::button("manage-queue", "Управлять очередью", false)
                .on_click(cx.listener(|v, _, w, cx| v.navigate(Tab::Queue, None, w, cx))),
        );
        let mut songs = column()
            .id("now-queue")
            .overflow_y_scroll()
            .min_h_0()
            .flex_1()
            .gap_2();
        for (pos, &i) in self
            .lib
            .queue
            .iter()
            .enumerate()
            .skip(self.lib.cursor)
            .take(31)
        {
            let t = &s.tracks[i];
            songs = songs.child(
                div()
                    .id(("queued-track", pos))
                    .truncate()
                    .text_sm()
                    .cursor_pointer()
                    .when(pos == self.lib.cursor, |r| {
                        r.text_color(rgb(self.palette().4))
                            .font_weight(FontWeight::BOLD)
                    })
                    .child(format!("{} · {}", t.title, t.artist))
                    .on_click(cx.listener(move |v, _, _, cx| {
                        if pos != v.lib.cursor && v.lib.queue.get(pos) == Some(&i) {
                            v.lib.cursor = pos;
                            v.play(i, cx)
                        }
                    })),
            );
        }
        panel.child(songs)
    }

    fn lyric_panel(&self, cx: &mut Context<Self>) -> Div {
        let mut panel = column().gap_3().h(px(284.));
        if self.current.is_none() {
            return panel.child("Выберите трек");
        }
        panel = panel.child(
            Self::button("lyrics-open", "Открыть LRC", false)
                .on_click(cx.listener(|v, _, _, cx| v.import_lyrics(cx))),
        );
        let lines = &self.lib.lyrics;
        if lines.is_empty() {
            return panel.child("Файл с временными метками останется на этом Mac до смены трека или закрытия плеера.");
        }
        let active = lines
            .partition_point(|line| line.at <= self.elapsed)
            .checked_sub(1);
        for (n, line) in lines
            .iter()
            .enumerate()
            .skip(active.unwrap_or(0).saturating_sub(2))
            .take(6)
        {
            let at = line.at;
            panel = panel.child(
                div()
                    .id(("line", n))
                    .cursor_pointer()
                    .truncate()
                    .when(active == Some(n), |r| {
                        r.text_color(rgb(self.palette().4))
                            .font_weight(FontWeight::BOLD)
                    })
                    .child(line.words.clone())
                    .on_click(cx.listener(move |v, _, _, cx| {
                        v.seek_to(at);
                        cx.notify()
                    })),
            );
        }
        panel
    }
    pub fn deck(&self, mini: bool, cx: &mut Context<Self>) -> Div {
        let track = self
            .current
            .map(|i| &self.session.as_ref().unwrap().tracks[i]);
        let duration = track.map_or(0., |t| t.duration);
        let (preview, elapsed, fraction) = self.position(duration);
        let liked = track.is_some_and(|t| self.session.as_ref().unwrap().liked(t));
        let (_, fg, _, hover, accent) = self.palette();
        let muted = if self.light { 0x535159 } else { 0xbcbcc6 };
        let label = |text: String| label(text).text_color(rgb(muted));
        let wave = &self.lib.wave;
        let mut bars = row().relative().w(px(290.)).h(px(42.)).justify_between();
        for n in 0..97 {
            let a = n * wave.len() / 97;
            let b = ((n + 1) * wave.len() / 97).max(a + 1).min(wave.len());
            let height = wave[a..b].iter().max().copied().unwrap_or(0) as f32 / 255.;
            bars = bars.child(
                div()
                    .rounded_full()
                    .w(px(2.))
                    .h(px(3. + height * 34.))
                    .bg(rgb(if (n as f32) < fraction * 97. {
                        accent
                    } else {
                        if self.light { 0xb1aeb3 } else { 0x666872 }
                    })),
            )
        }
        let hover_time = self
            .wave_hover
            .filter(|_| self.drag.is_none() && duration > 0.);
        let seek = if duration > 0. {
            if let Some(position) = hover_time {
                bars = bars.child(
                    div()
                        .absolute()
                        .left(px(288. * position))
                        .w(px(2.))
                        .h(px(38.))
                        .rounded_full()
                        .bg(rgb(accent))
                        .opacity(0.75),
                );
            }
            bars = bars.child(
                div()
                    .absolute()
                    .left(px(287. * fraction))
                    .w(px(3.))
                    .h(px(40.))
                    .rounded_full()
                    .bg(rgb(fg)),
            );
            self.slider(bars, "seek", Control::Seek, cx)
        } else {
            bars.id("seek")
        };
        let art = self.lib.cover.clone();
        let artwork = row()
            .id("artwork")
            .size(px(52.))
            .flex_shrink_0()
            .justify_center()
            .rounded_lg()
            .bg(rgb(hover))
            .when(art.is_none(), |v| v.child(icon(Glyph::Disc3, ORANGE)))
            .when_some(art, |v, c| {
                v.child(img(c).size_full().rounded_lg().object_fit(ObjectFit::Cover))
            });
        let info = row()
            .gap_3()
            .min_w_0()
            .when(mini, |r| r.w(px(290.)))
            .when(!mini, |r| r.flex_1().max_w(px(450.)))
            .child(artwork.when(!mini, |a| {
                a.cursor_pointer().on_click(
                    cx.listener(|v, _, w, cx| v.show_page(management::Page::Player, w, cx)),
                )
            }))
            .when(!mini, |r| {
                let direction = if self.backwards { -1. } else { 1. };
                r.child(self.track_info(false, cx).relative().with_animation(
                    ("change-song", self.lib.generation),
                    Animation::new(Duration::from_millis(220)),
                    move |v, t| {
                        let n = if unsafe { sb_reduce_motion() } {
                            0.
                        } else {
                            (1. - t).powi(3)
                        };
                        v.left(px(16. * direction * n)).opacity(1. - n)
                    },
                ))
            })
            .when(mini, |r| {
                r.child(
                    column()
                        .flex_1()
                        .min_w_0()
                        .gap_1()
                        .child(
                            div()
                                .truncate()
                                .font_weight(FontWeight::SEMIBOLD)
                                .child(track.map_or("SideB", |t| t.title.as_str()).to_owned()),
                        )
                        .child(
                            label(track.map_or("Мини-плеер", |t| t.artist.as_str()).to_owned())
                                .truncate(),
                        ),
                )
                .child(
                    tool(
                        "expand",
                        Glyph::Maximize2,
                        "Развернуть медиатеку · ⌘J",
                        muted,
                    )
                    .on_click(cx.listener(|v, _, w, cx| v.toggle_mini(w, cx))),
                )
            });
        let timeline = column().child(seek).child(
            row()
                .justify_between()
                .child(label(clock(elapsed)))
                .child(if let Some(d) = preview {
                    let time = (elapsed * 10.).floor() as u64;
                    label(format!(
                        "{} · {}.{}",
                        if d.fine {
                            "Точно"
                        } else {
                            "Перемотка"
                        },
                        clock(elapsed),
                        time % 10
                    ))
                    .text_color(rgb(accent))
                } else if let Some(pos) = hover_time {
                    label(format!("↦ {}", clock(duration * f64::from(pos)))).text_color(rgb(accent))
                } else {
                    label(if track.is_none() {
                        String::new()
                    } else if self.pending_start {
                        "Продолжить · Пробел".to_string()
                    } else if self.status == 1 {
                        "Загрузка…".to_string()
                    } else if self.rate == 0 {
                        "Офлайн · Opus".to_string()
                    } else {
                        format!("Opus · {}", self.rate)
                    })
                })
                .child(label(duration_label(duration))),
        );
        let white = fg;
        let transport = row()
            .gap_2()
            .child(
                tool("prev", Glyph::SkipBack, "Предыдущий · ⌘←", white)
                    .on_click(cx.listener(|v, _, _, cx| v.step(-1, cx))),
            )
            .child(
                row()
                    .id("play")
                    .size(px(if mini { 56. } else { 46. }))
                    .rounded_full()
                    .justify_center()
                    .bg(rgb(ORANGE))
                    .cursor_pointer()
                    .hover(|s| s.bg(rgb(0xff9a70)))
                    .child(
                        icon(
                            if self.status == 0 {
                                Glyph::Play
                            } else {
                                Glyph::Pause
                            },
                            INK,
                        )
                        .with_size(px(25.))
                        .with_animation(
                            ("play-state", usize::from(self.status == 0)),
                            Animation::new(Duration::from_millis(200)),
                            |icon, t| {
                                icon.with_size(px(if unsafe { sb_reduce_motion() } {
                                    25.
                                } else {
                                    25. + 4. * (t * std::f32::consts::PI).sin()
                                }))
                            },
                        ),
                    )
                    .on_click(cx.listener(|v, _, _, cx| v.toggle_play(cx))),
            )
            .child(
                tool("next", Glyph::SkipForward, "Следующий · ⌘→", white)
                    .on_click(cx.listener(|v, _, _, cx| v.step(1, cx))),
            );
        let extras = row()
            .gap_1()
            .child(
                tool(
                    "repeat",
                    if self.lib.repeat == 2 {
                        Glyph::Repeat1
                    } else {
                        Glyph::Repeat
                    },
                    ["Повтор выключен", "Повтор очереди", "Повтор трека"][self.lib.repeat as usize],
                    if self.lib.repeat == 0 { muted } else { ORANGE },
                )
                .on_click(cx.listener(|v, _, _, cx| {
                    v.lib.repeat = (v.lib.repeat + 1) % 3;
                    v.plan();
                    cx.notify()
                })),
            )
            .when_some(self.current, |el, i| {
                el.child(
                    tool(
                        "heart",
                        Glyph::Heart,
                        if liked {
                            "Убрать из любимых"
                        } else {
                            "В любимые"
                        },
                        if liked { accent } else { white },
                    )
                    .on_click(cx.listener(move |v, _, _, cx| v.like(i, cx))),
                )
            })
            .child(
                tool("queue", Glyph::ListMusic, "Очередь", muted)
                    .on_click(cx.listener(|v, _, w, cx| v.navigate(Tab::Queue, None, w, cx))),
            );
        let controls = if mini {
            column()
                .size_full()
                .gap_2()
                .items_center()
                .justify_center()
                .child(info)
                .child(timeline)
                .child(transport)
                .child(self.volume_row(true, cx))
        } else {
            row()
                .w_full()
                .h(px(86.))
                .px_5()
                .gap_4()
                .justify_between()
                .child(info)
                .child(transport)
                .child(timeline)
                .child(extras)
                .child(self.volume_row(false, cx))
        };
        column()
            .w_full()
            .flex_shrink_0()
            .when(mini, |v| v.h_full())
            .when(!mini, |v| {
                v.border_t_1()
                    .border_color(rgba(0x88888835))
                    .bg(rgb(if self.light { 0xfffefa } else { 0x20201d }))
            })
            .child(controls)
            .when(!self.message.is_empty(), |v| {
                v.child(label(self.message.into()).text_center().text_xs().pb_1())
            })
    }
}
#[derive(Clone, Copy)]
pub enum Control {
    Volume,
    Seek,
    Needle,
    Disc(Pixels),
}
pub struct Drag {
    fine: bool,
    control: Control,
    start: Pixels,
    span: Pixels,
    value: f32,
}
impl Drag {
    pub fn seek(x: Pixels, bounds: Bounds<Pixels>) -> Self {
        Self {
            control: Control::Seek,
            start: x,
            span: bounds.size.width,
            value: ((x - bounds.left()) / bounds.size.width).clamp(0., 1.),
            fine: false,
        }
    }
    // Integrate pointer deltas so changing Shift never moves the playhead by itself.
    fn scrub(&mut self, x: Pixels, fine: bool, duration: f32) {
        let span = if fine {
            (self.span.abs() * 5.).max(px(duration * 10.))
                * if self.span < px(0.) { -1. } else { 1. }
        } else {
            self.span
        };
        let next = (self.value + (x - self.start) / span).clamp(0., 1.);
        // Keep the edge anchored when the pointer leaves the waveform.
        self.start = if next == 0. || next == 1. {
            self.start + span * (next - self.value)
        } else {
            x
        };
        self.value = next;
        self.fine = fine;
    }
    fn at(&self, x: Pixels) -> f32 {
        ((x - self.start) / self.span).clamp(0., 1.)
    }
}

impl Desktop {
    pub fn cancel_seek(&mut self) {
        self.wave_hover = None;
        if self
            .drag
            .as_ref()
            .is_some_and(|d| !matches!(d.control, Control::Volume))
        {
            self.drag = None
        }
    }
    fn slider(
        &self,
        element: Div,
        id: &'static str,
        control: Control,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let hit = std::rc::Rc::new(std::cell::Cell::new(Bounds::<Pixels>::default()));
        let bounds = hit.clone();
        let hover_bounds = hit.clone();
        element
            .id(id)
            .cursor_pointer()
            .child(
                canvas(move |b, _, _| bounds.set(b), |_, _, _, _| ())
                    .absolute()
                    .size_full(),
            )
            .when(matches!(control, Control::Seek), |bar| {
                bar.on_mouse_move(cx.listener(move |v, e: &MouseMoveEvent, _, cx| {
                    let b = hover_bounds.get();
                    if v.drag.is_none() && b.size.width > px(0.) {
                        let pos = ((e.position.x - b.left()) / b.size.width).clamp(0., 1.);
                        if v.wave_hover != Some(pos) {
                            v.wave_hover = Some(pos);
                            cx.notify();
                        }
                    }
                }))
                .on_hover(cx.listener(|v, over: &bool, _, cx| {
                    if !over && v.wave_hover.take().is_some() {
                        cx.notify();
                    }
                }))
            })
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |v, e: &MouseDownEvent, _, cx| {
                    let b = hit.get();
                    if b.size.width > px(0.) {
                        v.wave_hover = None;
                        v.drag = Some(if matches!(control, Control::Seek) {
                            Drag::seek(e.position.x, b)
                        } else {
                            Drag {
                                fine: false,
                                control,
                                start: b.left(),
                                span: b.size.width,
                                value: 0.,
                            }
                        });
                        v.update_drag(e.position.x, e.modifiers.shift, cx);
                    }
                }),
            )
    }
    pub fn update_drag(&mut self, x: Pixels, fine: bool, cx: &mut Context<Self>) {
        let Some(d) = &mut self.drag else { return };
        if matches!(d.control, Control::Disc(_)) {
            return;
        }
        if matches!(d.control, Control::Volume) {
            d.value = d.at(x);
            self.sound.set_volume((d.value * 100.).round() as u8);
        } else if let (Some(i), Some(s)) = (self.current, &self.session) {
            d.scrub(x, fine, s.tracks[i].duration as f32);
        }
        cx.notify();
    }
    pub fn finish_drag(&mut self, e: &MouseUpEvent, _: &mut Window, cx: &mut Context<Self>) {
        self.update_drag(e.position.x, e.modifiers.shift, cx);
        let Some(d) = self.drag.take() else { return };
        if let Control::Disc(y) = d.control {
            let dx = e.position.x - d.start;
            if dx.abs() >= px(52.) && dx.abs() > (e.position.y - y).abs() * 1.5 {
                if dx > px(0.) {
                    self.step(-1, cx)
                } else if self.lib.cursor + 1 < self.lib.queue.len() || self.lib.repeat == 1 {
                    self.step(1, cx)
                }
            }
        } else if matches!(d.control, Control::Volume) {
            self.save_sound(cx);
        } else if let (Some(i), Some(s)) = (self.current, &self.session) {
            let duration = s.tracks[i].duration;
            if duration > 0. {
                self.seek_to(duration * f64::from(d.value));
            }
        }
    }
    fn volume_row(&self, mini: bool, cx: &mut Context<Self>) -> Div {
        let (_, fg, muted, _, accent) = self.palette();
        let level = self.sound.level();
        let width = if mini { 184. } else { 98. };
        let symbol = match level {
            0 => Glyph::VolumeX,
            1..=49 => Glyph::Volume1,
            _ => Glyph::Volume2,
        };
        let track = row()
            .relative()
            .w(px(width))
            .h(px(32.))
            .child(
                div()
                    .rounded_full()
                    .w_full()
                    .h(px(4.))
                    .bg(rgb(if self.light { 0xcac6c3 } else { 0x51535e }))
                    .child(
                        div()
                            .h_full()
                            .rounded_full()
                            .bg(rgb(accent))
                            .w(relative(f32::from(level) / 100.)),
                    ),
            )
            .child(
                div()
                    .absolute()
                    .left(px(width * f32::from(level) / 100. - 6.))
                    .size(px(12.))
                    .rounded_full()
                    .bg(rgb(fg))
                    .shadow_sm(),
            );
        row()
            .gap_3()
            .child(
                tool(
                    "mute",
                    symbol,
                    if level == 0 {
                        "Включить звук"
                    } else {
                        "Выключить звук"
                    },
                    if level == 0 { accent } else { muted },
                )
                .on_click(cx.listener(|v, _, _, cx| {
                    v.sound.toggle_mute();
                    v.save_sound(cx)
                })),
            )
            .child(self.slider(track, "volume", Control::Volume, cx))
            .when(mini, |r| {
                r.child(
                    label(format!("{level}%"))
                        .text_color(rgb(muted))
                        .w(px(44.))
                        .text_right(),
                )
            })
    }
}

#[::core::prelude::v1::test]
fn drag_bounds_and_needle_direction() {
    let mut drag = Drag {
        fine: false,
        control: Control::Volume,
        start: px(10.),
        span: px(100.),
        value: 0.,
    };
    assert_eq!(drag.at(px(0.)), 0.);
    assert_eq!(drag.at(px(60.)), 0.5);
    assert_eq!(drag.at(px(140.)), 1.);
    drag.control = Control::Needle;
    drag.span = px(-42.);
    drag.scrub(px(-11.), false, 200.);
    assert_eq!(drag.value, 0.5);
    drag.scrub(px(-11.), true, 200.);
    assert_eq!(drag.value, 0.5);
    drag.scrub(px(-21.), true, 200.);
    assert!((drag.value - 0.505).abs() < 1e-6);
    drag.scrub(px(-50.), false, 200.);
    assert_eq!(drag.value, 1.);
    let mut drag = Drag::seek(
        px(145.),
        Bounds::new(point(px(0.), px(0.)), size(px(290.), px(42.))),
    );
    assert_eq!(drag.value, 0.5);
    drag.scrub(px(340.), false, 200.);
    drag.scrub(px(300.), false, 200.);
    assert_eq!(drag.value, 1.);
    drag.scrub(px(280.), true, 200.);
    assert_eq!(drag.value, 0.995);
}
