use super::*;
use management::Page;
const SIDEBAR: f32 = 212.;
use deck::{icon, tool};
use gpui_kit::assets::IconName as Glyph;
use gpui_kit::component::menu::{DropdownMenu, PopupMenuItem};
impl Desktop {
    pub fn palette(&self) -> (u32, u32, u32, u32, u32) {
        if self.light {
            (0xfbfaf7, 0x191a18, 0x65665f, 0xefece7, 0xaa3716)
        } else {
            (INK, 0xf7f3e9, MUTED, CARD, 0xff906c)
        }
    }
    pub fn system_light(win: &Window) -> bool {
        matches!(
            win.appearance(),
            WindowAppearance::Light | WindowAppearance::VibrantLight
        )
    }
    pub fn apply_theme(&mut self, win: &mut Window, cx: &mut Context<Self>) {
        self.light = if self.sound.system_theme {
            Self::system_light(win)
        } else {
            self.sound.light
        };
        Theme::change(
            if self.light {
                ThemeMode::Light
            } else {
                ThemeMode::Dark
            },
            Some(win),
            cx,
        );
        cx.notify()
    }
    pub fn logout(&mut self, win: &mut Window, cx: &mut Context<Self>) {
        self.manager = Default::default();
        for field in [&self.query, &self.secret] {
            field.update(cx, |f, cx| f.set_value("", win, cx));
        }
        self.busy = false;
        let cleared = if self.session.as_ref().is_some_and(|s| s.api.local) {
            let _ = self.save_queue_state();
            local::deactivate()
        } else {
            self.forget_queue();
            storage::forget()
        };
        self.stop();
        self.epoch += 1;
        self.spin.update(cx, |spin, cx| spin.clear(cx));
        self.lib = Library::default();
        self.list_name
            .update(cx, |field, cx| field.set_value("", win, cx));
        self.visible.clear();
        self.message = if cleared {
            ""
        } else {
            "Не удалось сбросить сохранённый вход"
        };
        self.session = None;
        self.search
            .update(cx, |field, cx| field.set_value("", win, cx));
        cx.notify()
    }
    pub fn enqueue(&mut self, i: usize, cx: &mut Context<Self>) {
        self.lib.queue.push(i);
        self.lib.protected_until = self.lib.queue.len() - 1;
        if self.lib.tab == Tab::Queue {
            self.filter(cx)
        }
        self.plan();
        if self.current.is_none() && self.lib.queue.len() == 1 {
            self.lib.cursor = 0;
            self.play(i, cx)
        }
        cx.notify()
    }
    pub fn remove(&mut self, slot: usize, cx: &mut Context<Self>) {
        if slot >= self.lib.queue.len() || self.current.is_some() && self.lib.cursor == slot {
            return;
        }
        self.lib.queue.remove(slot);
        if slot <= self.lib.protected_until {
            self.lib.protected_until = self.lib.protected_until.saturating_sub(1);
        }
        if slot < self.lib.cursor {
            self.lib.cursor -= 1
        }
        self.plan();
        self.filter(cx);
    }
    pub fn sidebar(&self, win: &Window, cx: &mut Context<Self>) -> Div {
        let (_, fg, muted, hover, accent) = self.palette();
        let session = self.session.as_ref().unwrap();
        let page = self.manager.page;
        let mut bar = column()
            .h_full()
            .flex_shrink_0()
            .w(px(SIDEBAR))
            .bg(rgb(if self.light { 0xf1f0eb } else { 0x20201d }))
            .border_r_1()
            .border_color(rgba(0x88888828))
            .px_4()
            .py_5()
            .gap_1()
            .child(
                row()
                    .px_3()
                    .gap_2()
                    .mb_5()
                    .text_3xl()
                    .font_weight(FontWeight::BOLD)
                    .child(
                        row()
                            .size(px(30.))
                            .rounded_full()
                            .justify_center()
                            .bg(rgb(ORANGE))
                            .child(
                                row()
                                    .size(px(18.))
                                    .rounded_full()
                                    .justify_center()
                                    .bg(rgb(INK))
                                    .child(div().size(px(6.)).rounded_full().bg(rgb(0xffffff))),
                            ),
                    )
                    .child(heading().child("SideB")),
            );
        let entry = |id: &'static str, glyph, title: &'static str, selected| {
            row()
                .id(id)
                .px_3()
                .gap_3()
                .h(px(37.))
                .rounded_lg()
                .cursor_pointer()
                .text_sm()
                .font_weight(FontWeight::SEMIBOLD)
                .when(selected, |r| {
                    r.font_weight(FontWeight::BOLD)
                        .bg(rgb(if self.light { 0xf9e5d9 } else { 0x462b22 }))
                        .text_color(rgb(accent))
                })
                .when(!selected, |r| r.hover(|r| r.bg(rgb(hover))))
                .child(icon(glyph, if selected { accent } else { fg }))
                .child(title)
        };
        bar = bar.child(
            entry("home", Glyph::House, "Главная", page == Some(Page::Home))
                .on_click(cx.listener(|v, _, w, cx| v.show_page(Page::Home, w, cx))),
        );
        let queue = self.lib.tab == Tab::Queue;
        bar = bar.child(
            entry(
                "library",
                Glyph::Library,
                "Библиотека",
                page.is_none() && !queue || page == Some(Page::History),
            )
            .on_click(cx.listener(|v, _, w, cx| {
                w.blur(cx);
                if v.lib.tab == Tab::Queue {
                    v.navigate(Tab::Tracks, None, w, cx)
                } else {
                    v.leave_management(w, cx)
                }
            })),
        );
        let link = |id: &'static str, glyph, target: Page| {
            entry(id, glyph, target.name(), page == Some(target))
                .on_click(cx.listener(move |v, _, w, cx| v.show_page(target, w, cx)))
        };
        bar = bar.child(link("network-search", Glyph::Search, Page::Search));
        if !session.offline {
            bar = bar
                .child(
                    entry(
                        "report",
                        Glyph::ChartColumn,
                        if self.lib.report_loading {
                            "Загружаем…"
                        } else {
                            "Статистика"
                        },
                        false,
                    )
                    .on_click(cx.listener(|v, _, _, cx| v.report(cx))),
                )
                .child(link("jobs", Glyph::Download, Page::Jobs));
        }
        bar = bar.child(
            entry(
                "queue-nav",
                Glyph::ListMusic,
                "Очередь",
                page.is_none() && queue,
            )
            .child(div().flex_1())
            .child(div().text_xs().child(self.lib.queue.len().to_string()))
            .on_click(cx.listener(|v, _, w, cx| v.navigate(Tab::Queue, None, w, cx))),
        );
        if !session.offline {
            bar = bar
                .child(link("operations", Glyph::Activity, Page::Operations))
                .child(link("metadata", Glyph::ListChecks, Page::Metadata));
        }
        bar.child(
            entry(
                "settings",
                Glyph::Settings,
                "Настройки",
                page.is_some_and(Page::settings),
            )
            .on_click(cx.listener(|v, _, w, cx| v.settings(w, cx))),
        )
        .child(div().flex_1())
        .child(
            entry(
                "player",
                Glyph::Disc3,
                Page::Player.name(),
                page == Some(Page::Player),
            )
            .on_click(cx.listener(|v, _, w, cx| v.show_page(Page::Player, w, cx))),
        )
        .child(
            row()
                .justify_center()
                .mt_1()
                .mb_4()
                .child(self.wave_button(cx)),
        )
        .child(
            row()
                .pl_3()
                .pt_3()
                .border_t_1()
                .border_color(rgba(0x88888835))
                .justify_between()
                .child(
                    label(if session.offline {
                        "Офлайн"
                    } else if session.api.local {
                        "На этом Mac"
                    } else {
                        "Сервер SideB"
                    })
                    .text_color(rgb(muted)),
                )
                .when(!win.is_fullscreen(), |r| {
                    r.child(
                        tool("compact", Glyph::Minimize2, "Мини-плеер · ⌘J", muted)
                            .on_click(cx.listener(|v, _, w, cx| v.toggle_mini(w, cx))),
                    )
                }),
        )
    }
    fn tab_button(
        &self,
        id: impl Into<ElementId>,
        name: &'static str,
        active: bool,
    ) -> Stateful<Div> {
        let (_, _, muted, _, accent) = self.palette();
        div()
            .id(id)
            .py_3()
            .text_sm()
            .cursor_pointer()
            .font_weight(FontWeight::SEMIBOLD)
            .text_color(rgb(if active { accent } else { muted }))
            .border_b_2()
            .border_color(if active { rgb(ORANGE).into() } else { rgba(0) })
            .hover(|r| r.text_color(rgb(accent)))
            .child(name)
    }
    pub fn page_tab(&self, page: Page, cx: &mut Context<Self>) -> Stateful<Div> {
        self.tab_button(
            ("section", page as usize),
            page.name(),
            self.manager.page == Some(page),
        )
        .on_click(cx.listener(move |v, _, w, cx| v.show_page(page, w, cx)))
    }
    pub fn browser(&self, win: &Window, cx: &mut Context<Self>) -> Div {
        let (bg, fg, muted, hover, accent) = self.palette();
        if self.manager.page.is_some() {
            return self.management_panel(cx);
        }
        let tab = self.lib.tab;
        let grouped = self.browsing();
        let count = if grouped {
            self.lib.groups.len()
        } else {
            self.visible.len()
        };
        let online = !self.session.as_ref().unwrap().offline;
        let mut nav = row().gap_5().border_b_1().border_color(rgba(0x88888835));
        for t in Tab::LIBRARY {
            nav = nav.child(
                self.tab_button(("nav", t as usize), t.name(), tab == t)
                    .on_click(cx.listener(move |v, _, w, cx| v.navigate(t, None, w, cx))),
            );
        }
        if online {
            nav = nav.child(self.page_tab(Page::History, cx));
        }
        let search = row()
            .gap_2()
            .justify_between()
            .child(
                div()
                    .flex_1()
                    .max_w(px(480.))
                    .child(Input::new(&self.search)),
            )
            .child(
                tool(
                    "all-search",
                    Glyph::Search,
                    "Enter · Поиск в медиатеке и SiftMesh",
                    muted,
                )
                .label(if online {
                    "Найти"
                } else {
                    "В медиатеке"
                })
                .on_click(cx.listener(|v, _, w, cx| v.search_everywhere(w, cx))),
            )
            .when(online, |r| {
                r.child(
                    tool("reload", Glyph::RefreshCw, "Обновить медиатеку", muted)
                        .label("Обновить")
                        .on_click(cx.listener(|v, _, _, cx| v.refresh(cx))),
                )
            });
        let header = row()
            .gap_3()
            .when(self.lib.detail.is_some(), |s| {
                s.child(
                    tool("back", Glyph::ArrowLeft, "Назад", fg)
                        .on_click(cx.listener(|v, _, w, cx| v.back(w, cx))),
                )
            })
            .when(!self.lib.summary.is_empty(), |h| {
                let session = self.session.as_ref().unwrap();
                if let Some(avatar) = self.lib.avatar.clone() {
                    return h.child(
                        img(avatar)
                            .size(px(112.))
                            .rounded_full()
                            .object_fit(ObjectFit::Cover),
                    );
                }
                let cached = |i: usize| self.lib.thumbs.get(session.tracks[i].cover_key());
                // Fall back to an already loaded release without fetching off-screen albums.
                let portrait = self
                    .lib
                    .portrait
                    .filter(|&i| !matches!(cached(i), Some(None)))
                    .or_else(|| {
                        self.lib
                            .releases
                            .iter()
                            .filter_map(|g| g.artwork(session))
                            .find(|&i| matches!(cached(i), Some(Some(_))))
                    });
                if let Some(i) = portrait
                    && self.needs_cover(&session.tracks[i])
                    && self.lib.loading.len() < 3
                {
                    Self::defer_art(self.epoch, vec![i], false, &cx.entity(), cx);
                }
                h.child(self.artwork(portrait, 94., tab == Tab::Artists, &self.lib.heading))
            })
            .child(
                column()
                    .flex_1()
                    .min_w_0()
                    .gap_1()
                    .child(
                        row()
                            .gap_3()
                            .child(
                                heading()
                                    .text_2xl()
                                    .truncate()
                                    .child(self.lib.heading.clone()),
                            )
                            .when(self.lib.detail.is_none(), |r| {
                                r.child(
                                    div()
                                        .text_lg()
                                        .text_color(rgb(muted))
                                        .child(count.to_string()),
                                )
                            }),
                    )
                    .when(!self.lib.summary.is_empty(), |v| {
                        v.child(
                            label(self.lib.summary.clone())
                                .text_color(rgb(muted))
                                .truncate(),
                        )
                    }),
            );
        let grid = grouped && tab != Tab::Lists && !self.lib.as_list;
        let actions = row()
            .gap_2()
            .when(self.lib.detail.is_none() && !tab.sorts().is_empty(), |s| {
                let view = cx.entity();
                let selected = self.lib.sort;
                let label = tab
                    .sorts()
                    .iter()
                    .find(|(order, _)| *order == selected)
                    .unwrap()
                    .1;
                s.child(
                    tool("sort", Glyph::ArrowDownWideNarrow, "Сортировка", muted)
                        .label(label)
                        .dropdown_menu(move |mut menu, _, _| {
                            for &(order, name) in tab.sorts() {
                                let target = view.clone();
                                menu = menu.item(
                                    PopupMenuItem::new(name)
                                        .checked(order == selected)
                                        .on_click(move |_, _, cx| {
                                            target.update(cx, |v, cx| {
                                                v.lib.sort = order;
                                                v.filter(cx);
                                            })
                                        }),
                                );
                            }
                            menu
                        }),
                )
            })
            .when(grouped && tab != Tab::Lists, |s| {
                s.child(
                    tool(
                        "grid",
                        Glyph::LayoutGrid,
                        "Сетка",
                        if grid { accent } else { muted },
                    )
                    .on_click(cx.listener(|v, _, _, cx| {
                        v.lib.as_list = false;
                        cx.notify()
                    })),
                )
                .child(
                    tool(
                        "list",
                        Glyph::List,
                        "Список",
                        if grid { muted } else { accent },
                    )
                    .on_click(cx.listener(|v, _, _, cx| {
                        v.lib.as_list = true;
                        cx.notify()
                    })),
                )
            })
            .when(!grouped && count > 0, |s| {
                s.child(
                    tool("start", Glyph::Play, "Слушать с начала", accent)
                        .label("Слушать")
                        .on_click(cx.listener(|v, _, _, cx| v.choose(0, cx))),
                )
                .child(
                    tool("mix", Glyph::Shuffle, "Перемешать", fg)
                        .on_click(cx.listener(|v, _, _, cx| v.shuffle(cx))),
                )
                .when(tab == Tab::Artists, |row| {
                    row.child(
                        tool(
                            "artist-wave",
                            Glyph::AudioLines,
                            "Моя волна по исполнителю",
                            accent,
                        )
                        .on_click(cx.listener(|v, _, _, cx| {
                            let Some(&seed) = v.visible.first() else {
                                return;
                            };
                            v.end_radio();
                            v.lib.queue = vec![seed];
                            v.lib.cursor = 0;
                            v.play(seed, cx);
                            v.radio(0, true, cx);
                        })),
                    )
                })
            });
        let actions = actions.when(
            !grouped
                && matches!(tab, Tab::Albums | Tab::Lists | Tab::Queue)
                && count > 0
                && (!matches!(tab, Tab::Albums)
                    || self.visible.iter().any(|&i| {
                        self.session.as_ref().unwrap().tracks[i]
                            .mesh_version
                            .is_none()
                    }))
                && !self.session.as_ref().unwrap().offline,
            |r| {
                r.child(
                    tool(
                        "download-all",
                        Glyph::Download,
                        "Скачать все показанные треки",
                        accent,
                    )
                    .on_click(cx.listener(|v, _, _, cx| v.download_all(v.visible.clone(), cx))),
                )
            },
        );
        let mut body = column()
            .p_6()
            .h_full()
            .flex_1()
            .min_w_0()
            .gap_4()
            .bg(rgb(bg))
            .text_color(rgb(fg))
            .child(search)
            .when(online && !self.search.read(cx).value().trim().is_empty(),|v| v.child(label("Enter · Медиатека и SiftMesh. В SiftMesh участникам видны текст запроса и IP.").text_color(rgb(muted))))
            .when(tab != Tab::Queue, |v| v.child(nav))
            .child(header.child(actions));
        if !self.lib.catalog_status.is_empty() {
            body = body.child(label(self.lib.catalog_status).text_color(rgb(muted)));
        }
        let pending = self.lib.batch.len() + self.lib.downloading.len();
        if pending > 0 {
            body = body.child(
                label(format!(
                    "Осталось загрузить · {pending}    Ошибок · {}",
                    self.lib.failed
                ))
                .text_color(rgb(muted)),
            )
        }
        if (tab == Tab::Lists || (tab == Tab::Queue && !self.lib.queue.is_empty()))
            && !self.session.as_ref().unwrap().offline
        {
            body = body.child(
                row()
                    .gap_3()
                    .when(tab == Tab::Lists, |r| {
                        r.child(
                            tool(
                                "reload-lists",
                                Glyph::RefreshCw,
                                "Обновить плейлисты",
                                muted,
                            )
                            .on_click(cx.listener(|v, _, w, cx| v.refresh_lists(w, cx))),
                        )
                    })
                    .child(div().flex_1().min_w_0().child(Input::new(&self.list_name)))
                    .child(
                        Self::button(
                            "save",
                            if self.lib.saving {
                                "Сохранение…"
                            } else {
                                if tab == Tab::Queue {
                                    "Сохранить очередь"
                                } else if grouped {
                                    "Создать"
                                } else {
                                    "Переименовать"
                                }
                            },
                            true,
                        )
                        .text_sm()
                        .on_click(cx.listener(|v, _, w, cx| v.save_queue(w, cx))),
                    ),
            );
        }
        if count == 0 {
            let message = if !self.search.read(cx).value().is_empty() {
                "Ничего не найдено"
            } else {
                match tab {
                    Tab::Downloads => "Скачайте трек кнопкой со стрелкой вниз",
                    Tab::Queue => "Выберите трек или добавьте его в очередь",
                    Tab::Liked => "Нажмите на сердце рядом с треком",
                    Tab::Lists if !grouped => "Добавляйте треки из медиатеки правой кнопкой мыши",
                    Tab::Lists => "Создайте первый плейлист",
                    _ => "Здесь пока нет треков",
                }
            };
            return body.child(
                column()
                    .flex_1()
                    .items_center()
                    .justify_center()
                    .gap_3()
                    .text_color(rgb(muted))
                    .child(icon(Glyph::Music, muted))
                    .child(message)
                    .when(
                        self.session.as_ref().is_some_and(|s| !s.offline)
                            && matches!(tab, Tab::Tracks | Tab::Albums | Tab::Artists),
                        |v| {
                            v.child(
                                Self::button("discover", "Найти", true).on_click(
                                    cx.listener(|v, _, w, cx| v.search_everywhere(w, cx)),
                                ),
                            )
                        },
                    ),
            );
        }
        let album = tab == Tab::Albums && !grouped;
        let width = f32::from(win.viewport_size().width) - SIDEBAR - 48.;
        let artist = tab == Tab::Artists && !grouped;
        let paged = artist && !self.lib.all_songs;
        let offset = if paged { self.lib.song_page * 5 } else { 0 };
        let shown = if paged {
            count.saturating_sub(offset).min(5)
        } else {
            count
        };
        let wide = width >= 850.;
        let inspector = artist
            && (self.lib.card.description.is_some()
                || self.lib.card.details.is_some()
                || self.visible.iter().any(|&i| {
                    self.session.as_ref().unwrap().tracks[i]
                        .genre
                        .as_ref()
                        .is_some_and(|g| !g.is_empty())
                }));
        let width = if paged && wide && inspector {
            width - 255.
        } else {
            width
        };
        let cols = if grid {
            ((width / 170.) as usize).clamp(3, 10)
        } else {
            1
        };
        let edge = (width / cols as f32).floor() - 20.;
        let view = cx.entity();
        let list = uniform_list(
            (
                "catalog",
                tab as usize * 3 + usize::from(grouped) + usize::from(grid),
            ),
            shown.div_ceil(cols),
            move |range, _, cx| {
                let range = range.start + offset..range.end + offset;
                // Resolve covers only for rows in the viewport. Defer mutation until layout finishes.
                let visible = view.read(cx);
                let Some(session) = &visible.session else {
                    return vec![];
                };
                let missing = (range.start * cols..(range.end * cols).min(count))
                    .filter_map(|n| {
                        let i = if grouped {
                            visible.lib.groups.get(n)?.artwork(session)?
                        } else {
                            *visible.visible.get(n)?
                        };
                        let t = &session.tracks[i];
                        (visible.needs_cover(t)
                            && (grouped
                                || (!visible.lib.thumbs.contains_key(&t.row_key())
                                    && !visible.lib.loading.contains(&t.row_key()))))
                        .then_some(i)
                    })
                    .take(if album {
                        0
                    } else {
                        3usize.saturating_sub(visible.lib.loading.len())
                    })
                    .collect::<Vec<_>>();
                Self::defer_art(visible.epoch, missing, !grouped, &view, cx);
                let app = view.read(cx);
                let Some(s) = &app.session else { return vec![] };
                range
                    .filter_map(|pos| {
                        if grid {
                            let mut cards = row().id(("shelf", pos)).w_full().h(px(edge + 80.));
                            for index in pos * cols..((pos + 1) * cols).min(count) {
                                let group = app.lib.groups.get(index)?;
                                cards = cards.child(app.card(group, index, edge, &view));
                            }
                            return Some(cards.into_any_element());
                        }
                        let target = view.clone();
                        let base = row()
                            .w_full()
                            .id(("row", pos))
                            .gap_3()
                            .px_3()
                            .h(px(if grouped {
                                70.
                            } else if album {
                                50.
                            } else {
                                60.
                            }))
                            .rounded_lg()
                            .cursor_pointer()
                            .hover(|v| v.bg(rgb(hover)));
                        if grouped {
                            let g = app.lib.groups.get(pos)?;
                            let key = g.key.clone();
                            let play = view.clone();
                            return Some(
                                base.child(app.artwork(
                                    g.artwork(s),
                                    52.,
                                    tab == Tab::Artists,
                                    &g.title,
                                ))
                                .child(
                                    column()
                                        .flex_1()
                                        .min_w_0()
                                        .gap_1()
                                        .child(
                                            div()
                                                .truncate()
                                                .font_weight(FontWeight::SEMIBOLD)
                                                .child(g.title.clone()),
                                        )
                                        .child(
                                            label(g.caption(s)).text_color(rgb(muted)).truncate(),
                                        ),
                                )
                                .when(!g.tracks.is_empty(), |v| {
                                    v.child(
                                        tool(("play-group", pos), Glyph::Play, "Слушать", accent)
                                            .on_click(move |_, _, cx| {
                                                cx.stop_propagation();
                                                play.update(cx, |v, cx| v.play_group(pos, cx));
                                            }),
                                    )
                                })
                                .child(icon(Glyph::ChevronRight, muted))
                                .on_click(move |_, w, cx| {
                                    target.update(cx, |v, cx| {
                                        v.navigate(tab, Some(key.clone()), w, cx)
                                    })
                                })
                                .into_any_element(),
                            );
                        }
                        let i = *app.visible.get(pos)?;
                        let slot = app.lib.slots[pos];
                        let t = &s.tracks[i];
                        let liked = s.liked(t);
                        let cover = app
                            .lib
                            .thumbs
                            .get(t.cover_key())
                            .or_else(|| app.lib.thumbs.get(&t.row_key()))
                            .cloned()
                            .flatten()
                            .filter(|_| !album);
                        let selected =
                            app.current == Some(i) && (tab != Tab::Queue || slot == app.lib.cursor);
                        let playing = view.clone();
                        let add = view.clone();
                        let link = |text: String, destination: Tab, key: String| {
                            let target = view.clone();
                            let enabled = !text.is_empty();
                            label(text)
                                .truncate()
                                .text_color(rgb(muted))
                                .id((destination.name(), pos))
                                .when(enabled, |link| {
                                    link.hover(|v| v.underline()).on_click(move |_, w, cx| {
                                        cx.stop_propagation();
                                        target.update(cx, |v, cx| {
                                            v.navigate(destination, Some(key.clone()), w, cx)
                                        })
                                    })
                                })
                        };
                        let mut item = base
                            .when(selected, |v| v.bg(rgb(hover)))
                            .child(
                                row()
                                    .size(px(44.))
                                    .justify_center()
                                    .when_some(cover.clone().filter(|_| !selected), |v, c| {
                                        v.child(
                                            img(c)
                                                .size_full()
                                                .rounded_lg()
                                                .object_fit(ObjectFit::Cover),
                                        )
                                    })
                                    .when(selected, |v| {
                                        v.child(icon(
                                            if app.status == 2 {
                                                Glyph::AudioLines
                                            } else {
                                                Glyph::Pause
                                            },
                                            accent,
                                        ))
                                    })
                                    .when(!selected && cover.is_none(), |v| {
                                        v.child(
                                            label(if album {
                                                library::track_label(t, slot, app.lib.multi_disc)
                                            } else {
                                                (pos + 1).to_string()
                                            })
                                            .text_color(rgb(muted)),
                                        )
                                    }),
                            )
                            .child(
                                column()
                                    .min_w_0()
                                    .flex_1()
                                    .gap_1()
                                    .child(
                                        div()
                                            .truncate()
                                            .text_color(rgb(if selected { accent } else { fg }))
                                            .child(t.title.clone()),
                                    )
                                    .when(!album || t.artist != t.owner(), |v| {
                                        let subtitle = if tab == Tab::Queue
                                            && let Some(pick) = app.lib.picks.get(&i)
                                        {
                                            format!("{} · {}", t.artist, pick.reason)
                                        } else {
                                            t.artist.clone()
                                        };
                                        v.child(link(
                                            subtitle,
                                            Tab::Artists,
                                            t.credits()[0].0.clone(),
                                        ))
                                    }),
                            )
                            .when(!album, |r| {
                                r.child(
                                    link(t.album.clone(), Tab::Albums, t.album_key())
                                        .w(px((width * 0.24).floor())),
                                )
                            })
                            .child(label(duration_label(t.duration)).text_color(rgb(muted)))
                            .child(
                                tool(
                                    ("like", pos),
                                    Glyph::Heart,
                                    if liked {
                                        "Убрать из любимых"
                                    } else {
                                        "В любимые"
                                    },
                                    if liked { accent } else { muted },
                                )
                                .on_click(move |_, _, cx| {
                                    cx.stop_propagation();
                                    target.update(cx, |v, cx| v.like(i, cx))
                                }),
                            )
                            .on_click(move |_, _, cx| {
                                playing.update(cx, |v, cx| {
                                    if selected {
                                        v.toggle_play(cx)
                                    } else {
                                        v.choose(pos, cx)
                                    }
                                })
                            });
                        let offline = s.files.contains_key(&t.id);
                        let busy = app.lib.downloading.contains(&i);
                        let pin = tab == Tab::Downloads && s.cached.contains(&t.id);
                        let remove = offline && tab == Tab::Downloads && !pin;
                        let (glyph, hint) = if busy {
                            (Glyph::Loader, "Загружается…")
                        } else if pin {
                            (Glyph::Download, "Закрепить в офлайне")
                        } else if remove {
                            (Glyph::Trash, "Удалить загрузку с Mac")
                        } else if t.mesh_version.is_some() {
                            (Glyph::Download, "Сохранить из SiftMesh в медиатеку")
                        } else if offline {
                            (Glyph::Check, "Показать в загрузках")
                        } else {
                            (Glyph::Download, "Скачать Opus на Mac")
                        };
                        let dl = view.clone();
                        item = item.child(
                            tool(
                                ("download", pos),
                                glyph,
                                hint,
                                if offline { accent } else { muted },
                            )
                            .on_click(move |_, w, cx| {
                                cx.stop_propagation();
                                dl.update(cx, |v, cx| {
                                    if pin {
                                        v.pin(i, cx)
                                    } else if remove {
                                        v.remove_download(i, cx)
                                    } else if offline {
                                        v.navigate(Tab::Downloads, None, w, cx)
                                    } else if !busy {
                                        v.download(i, cx)
                                    }
                                })
                            }),
                        );
                        if tab != Tab::Queue {
                            item = item.child(
                                tool(("add", pos), Glyph::ListPlus, "В конец очереди", muted)
                                    .on_click(move |_, _, cx| {
                                        cx.stop_propagation();
                                        add.update(cx, |v, cx| v.enqueue(i, cx))
                                    }),
                            )
                        } else if !selected {
                            item = item.child(
                                tool(("remove", pos), Glyph::X, "Убрать из очереди", muted)
                                    .on_click(move |_, _, cx| {
                                        cx.stop_propagation();
                                        add.update(cx, |v, cx| v.remove(slot, cx))
                                    }),
                            )
                        } else {
                            item = item.child(div().w(px(32.)))
                        }
                        Some(app.track_actions(item, view.clone(), i, slot))
                    })
                    .collect::<Vec<_>>()
            },
        );
        if artist {
            let page = self.lib.song_page;
            let pages = count.div_ceil(5);
            let popular = self
                .lib
                .card
                .rank(&self.session.as_ref().unwrap().tracks[self.visible[0]])
                != usize::MAX;
            let title = if popular {
                "Популярные треки"
            } else {
                "Треки"
            };
            let mut bar = row().gap_2().child(
                div()
                    .flex_1()
                    .text_xl()
                    .font_weight(FontWeight::BOLD)
                    .child(title),
            );
            if pages > 1 {
                bar = bar.child(
                    tool("all-songs", Glyph::Music, "Переключить список", accent)
                        .label(if paged { "Все" } else { "Свернуть" })
                        .on_click(cx.listener(|v, _, _, cx| {
                            v.lib.all_songs = !v.lib.all_songs;
                            cx.notify()
                        })),
                );
                if paged {
                    bar = bar
                        .child(
                            tool("prev-songs", Glyph::ArrowLeft, "Предыдущие треки", muted)
                                .on_click(cx.listener(move |v, _, _, cx| {
                                    v.lib.song_page = (page + pages - 1) % pages;
                                    cx.notify()
                                })),
                        )
                        .child(label(format!("{}/{}", page + 1, pages)).text_color(rgb(muted)))
                        .child(
                            tool("next-songs", Glyph::ChevronRight, "Следующие треки", accent)
                                .on_click(cx.listener(move |v, _, _, cx| {
                                    v.lib.song_page = (page + 1) % pages;
                                    cx.notify()
                                })),
                        );
                }
            }
            if paged {
                let mut main = column()
                    .flex_1()
                    .min_w_0()
                    .gap_3()
                    .child(bar)
                    .child(
                        div()
                            .relative()
                            .h(px(shown as f32 * 60.))
                            .flex_shrink_0()
                            .child(list.size_full())
                            .with_animation(
                                ("track-page", page),
                                Animation::new(Duration::from_millis(210)),
                                |v, t| {
                                    let n = if unsafe { sb_reduce_motion() } {
                                        0.
                                    } else {
                                        (1. - t).powi(3)
                                    };
                                    v.left(px(10. * n)).opacity(1. - 0.5 * n)
                                },
                            ),
                    )
                    .child(self.discography(width, cx));
                if !wide && inspector {
                    main = main.child(self.artist_info(cx))
                }
                let mut content = row().w_full().items_start().child(main);
                if wide && inspector {
                    content = content.child(self.artist_info(cx).w(px(255.)).pl_6())
                }
                return body.child(
                    div()
                        .id(("artist-scroll", self.lib.catalog_request))
                        .flex_1()
                        .min_h_0()
                        .overflow_y_scroll()
                        .child(content),
                );
            }
            body = body.child(bar);
        }
        body.child(list.flex_1().min_h_0().w_full())
    }
}

impl Desktop {
    pub(super) fn defer_art(
        epoch: usize,
        missing: Vec<usize>,
        row: bool,
        view: &Entity<Self>,
        cx: &mut App,
    ) {
        if !missing.is_empty() {
            let images = view.downgrade();
            cx.defer(move |cx| {
                _ = images.update(cx, |app, cx| {
                    if app.epoch == epoch {
                        for i in missing {
                            app.load_cover(i, row, cx)
                        }
                    }
                });
            });
        }
    }
    pub(super) fn needs_cover(&self, t: &api::Track) -> bool {
        t.cover == Some(true)
            && !self.lib.thumbs.contains_key(t.cover_key())
            && !self.lib.loading.contains(t.cover_key())
    }
    pub(super) fn artwork(
        &self,
        index: Option<usize>,
        edge: f32,
        artist: bool,
        title: &str,
    ) -> Div {
        let key = index
            .and_then(|i| self.session.as_ref()?.tracks.get(i))
            .map(api::Track::cover_key);
        self.artwork_for(key, edge, artist, title)
    }
    pub(super) fn artwork_for(
        &self,
        key: Option<&str>,
        edge: f32,
        artist: bool,
        title: &str,
    ) -> Div {
        let hue = title.chars().fold(0, |h, c| (h * 31 + c as u32) % 360) as f32 / 360.;
        let art = key.and_then(|k| self.lib.thumbs.get(k)).cloned().flatten();
        let radius = if artist { edge / 2. } else { 10. };
        row()
            .size(px(edge))
            .flex_shrink_0()
            .justify_center()
            .rounded(px(radius))
            .bg(hsla(hue, 0.40, 0.74, 1.))
            .when(art.is_none(), |v| {
                if artist {
                    let initials = title
                        .split_whitespace()
                        .take(2)
                        .filter_map(|s| s.chars().next())
                        .collect::<String>()
                        .to_uppercase();
                    v.font_weight(FontWeight::BOLD)
                        .text_size(px(edge * 0.3))
                        .text_color(rgb(INK))
                        .child(initials)
                } else {
                    v.child(icon(Glyph::Disc3, INK).size(px(edge * 0.65)))
                }
            })
            .when_some(art, |v, c| {
                v.child(
                    img(c)
                        .object_fit(ObjectFit::Cover)
                        .size_full()
                        .rounded(px(radius)),
                )
            })
    }
    fn card(
        &self,
        group: &library::Group,
        index: usize,
        edge: f32,
        view: &Entity<Self>,
    ) -> Stateful<Div> {
        let (_, fg, muted, hover, _) = self.palette();
        let tab = self.lib.tab;
        let artist = tab == Tab::Artists;
        let key = group.key.clone();
        let open = view.clone();
        let play = view.clone();
        let secondary = group.caption(self.session.as_ref().unwrap());
        column()
            .id(("card", index))
            .rounded_xl()
            .w(px(edge + 20.))
            .p(px(10.))
            .gap_2()
            .hover(|v| v.bg(rgb(hover)))
            .cursor_pointer()
            .child(
                self.artwork(
                    group.artwork(self.session.as_ref().unwrap()),
                    edge,
                    artist,
                    &group.title,
                )
                .relative()
                .child(
                    row()
                        .id(("play-group", index))
                        .absolute()
                        .bottom(px(8.))
                        .right(px(if artist { edge * 0.1 } else { 8. }))
                        .size(px(34.))
                        .rounded_full()
                        .justify_center()
                        .bg(rgb(INK))
                        .hover(|v| v.bg(rgb(0xb63c1c)))
                        .child(
                            tool(("play-card", index), Glyph::Play, "Слушать", 0xffffff).on_click(
                                move |_, _, cx| {
                                    cx.stop_propagation();
                                    play.update(cx, |v, cx| v.play_group(index, cx))
                                },
                            ),
                        ),
                ),
            )
            .child(
                column()
                    .min_w_0()
                    .when(artist, |v| v.text_center())
                    .child(
                        div()
                            .truncate()
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(rgb(fg))
                            .child(group.title.clone()),
                    )
                    .child(label(secondary).truncate().text_color(rgb(muted))),
            )
            .on_click(move |_, w, cx| {
                open.update(cx, |v, cx| v.navigate(tab, Some(key.clone()), w, cx))
            })
    }
    fn discography(&self, width: f32, cx: &mut Context<Self>) -> Div {
        let (_, fg, muted, hover, _) = self.palette();
        let s = self.session.as_ref().unwrap();
        let cols = ((width / 145.) as usize).clamp(2, 5);
        let edge = (width / cols as f32).floor() - 18.;
        let mut missing = Vec::new();
        let mut body = column().gap_3();
        let key = self.lib.detail.as_deref().unwrap_or("");
        let guest = |g: &library::Group| {
            matches!(
                g.sub.trim().to_lowercase().as_str(),
                "разные исполнители" | "сборник" | "various artists" | "va" | "v.a."
            ) || g
                .tracks
                .iter()
                .filter_map(|&i| s.tracks[i].artists.as_ref())
                .flatten()
                .filter(|a| a.key == key)
                .map(|a| a.role.as_deref() == Some("featured"))
                .reduce(|a, b| a && b)
                == Some(true)
        };
        for (featured, title) in [(false, "Альбомы"), (true, "Сборники и фиты")]
        {
            let mut cards = row().w_full().flex_wrap().items_start();
            // Keep both shelves and the track page inside the 64-cover cache.
            let section = usize::from(featured);
            let per_page = cols * 4;
            let releases = self
                .lib
                .releases
                .iter()
                .enumerate()
                .filter(|(_, g)| guest(g) == featured)
                .collect::<Vec<_>>();
            if releases.is_empty() {
                continue;
            }
            let pages = releases.len().div_ceil(per_page);
            let page = self.lib.release_pages[section].min(pages - 1);
            for (index, g) in releases.into_iter().skip(page * per_page).take(per_page) {
                if let Some(i) = g.artwork(s)
                    && self.needs_cover(&s.tracks[i])
                    && self.lib.loading.len() + missing.len() < 3
                {
                    missing.push(i);
                }
                let key = g.key.clone();
                let year = self
                    .lib
                    .card
                    .date(&s.tracks[g.tracks[0]])
                    .get(..4)
                    .unwrap_or("");
                cards = cards.child(
                    column()
                        .id(("release", index))
                        .p_2()
                        .gap_1()
                        .w(px(edge + 16.))
                        .rounded_lg()
                        .cursor_pointer()
                        .hover(|v| v.bg(rgb(hover)))
                        .child(self.artwork(g.artwork(s), edge, false, &g.title))
                        .child(div().truncate().text_color(rgb(fg)).child(g.title.clone()))
                        .child(
                            label(if year.is_empty() {
                                g.sub.clone()
                            } else {
                                year.to_owned()
                            })
                            .text_color(rgb(muted))
                            .truncate(),
                        )
                        .on_click(cx.listener(move |v, _, w, cx| {
                            v.navigate(Tab::Albums, Some(key.clone()), w, cx)
                        })),
                );
            }
            let mut heading = row().gap_2().child(
                div()
                    .flex_1()
                    .text_xl()
                    .font_weight(FontWeight::BOLD)
                    .child(title),
            );
            if pages > 1 {
                heading = heading
                    .child(
                        tool(
                            ("prev-releases", section),
                            Glyph::ArrowLeft,
                            "Предыдущие релизы",
                            muted,
                        )
                        .on_click(cx.listener(move |v, _, _, cx| {
                            v.lib.release_pages[section] = (page + pages - 1) % pages;
                            cx.notify()
                        })),
                    )
                    .child(label(format!("{}/{}", page + 1, pages)).text_color(rgb(muted)))
                    .child(
                        tool(
                            ("next-releases", section),
                            Glyph::ChevronRight,
                            "Следующие релизы",
                            fg,
                        )
                        .on_click(cx.listener(move |v, _, _, cx| {
                            v.lib.release_pages[section] = (page + 1) % pages;
                            cx.notify()
                        })),
                    );
            }
            body = body.child(heading).child(cards);
        }
        Self::defer_art(self.epoch, missing, false, &cx.entity(), cx);
        if !self.lib.related.is_empty() {
            let mut similar = row().flex_wrap().gap_2();
            for (i, (key, name)) in self.lib.related.iter().enumerate() {
                let key = key.clone();
                similar = similar.child(
                    div()
                        .id(("related", i))
                        .px_3()
                        .py_2()
                        .rounded_full()
                        .bg(rgb(hover))
                        .cursor_pointer()
                        .child(name.clone())
                        .on_click(cx.listener(move |v, _, w, cx| {
                            v.navigate(Tab::Artists, Some(key.clone()), w, cx)
                        })),
                );
            }
            body = body
                .child(
                    div()
                        .font_weight(FontWeight::BOLD)
                        .text_xl()
                        .child("Похожие исполнители"),
                )
                .child(label("По жанрам в медиатеке").text_color(rgb(muted)))
                .child(similar);
        }
        body
    }

    fn artist_info(&self, cx: &mut Context<Self>) -> Div {
        let (_, fg, muted, _, accent) = self.palette();
        let card = &self.lib.card;
        let mut panel = column().gap_3().text_sm().text_color(rgb(muted)).child(
            div()
                .text_color(rgb(fg))
                .text_lg()
                .font_weight(FontWeight::BOLD)
                .child("Об исполнителе"),
        );
        if let Some(text) = card
            .details
            .as_ref()
            .and_then(|d| d.bio.as_ref())
            .or(card.description.as_ref())
        {
            panel = panel.child(text.clone());
        }
        if let Some(title) = &card.article {
            let mut url = reqwest::Url::parse("https://ru.wikipedia.org/wiki/").unwrap();
            url.path_segments_mut().unwrap().pop_if_empty().push(title);
            panel = panel
                .child(
                    div()
                        .id("wiki")
                        .text_color(rgb(accent))
                        .cursor_pointer()
                        .child("Википедия · авторы статьи ↗")
                        .on_click(cx.listener(move |_, _, _, cx| cx.open_url(url.as_str()))),
                )
                .child(
                    div()
                        .id("license")
                        .text_color(rgb(accent))
                        .cursor_pointer()
                        .child("CC BY-SA 4.0 ↗")
                        .on_click(cx.listener(|_, _, _, cx| {
                            cx.open_url("https://creativecommons.org/licenses/by-sa/4.0/")
                        })),
                );
        }
        if let Some(people) = &card.members
            && !people.is_empty()
        {
            panel = panel
                .child(
                    div()
                        .text_color(rgb(fg))
                        .font_weight(FontWeight::BOLD)
                        .child("Участники · Wikidata"),
                )
                .child(
                    people
                        .iter()
                        .map(|p| p.name.as_str())
                        .collect::<Vec<_>>()
                        .join(", "),
                );
        }
        let s = self.session.as_ref().unwrap();
        let mut genres = self
            .visible
            .iter()
            .filter_map(|&i| s.tracks[i].genre.as_deref())
            .filter(|g| !g.is_empty())
            .collect::<Vec<_>>();
        genres.sort_unstable();
        genres.dedup();
        panel.child(genres.join(" · "))
    }
}
