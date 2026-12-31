use super::*;
use gpui_kit::component::menu::{ContextMenuExt, PopupMenuItem as Item};
use serde_json::{Value, json};

struct Moving(usize);
struct Preview(String);
impl Render for Preview {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        row()
            .max_w(px(280.))
            .p_3()
            .rounded_lg()
            .bg(rgb(CARD))
            .text_color(rgb(ORANGE))
            .child(div().truncate().child(self.0.clone()))
    }
}
pub enum Edit {
    Rename(String),
    Add(usize),
    Remove(usize),
    Move(usize, usize),
}
fn entry(t: &api::Track) -> Value {
    json!({"id":t.id,"recording":t.recording.as_deref().unwrap_or_default(),"artist":t.artist,"title":t.title,"album":t.album})
}
impl Desktop {
    pub fn save_queue(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        let Some(s) = &self.session else { return };
        let name = self.list_name.read(cx).value().trim().to_owned();
        if self.lib.tab == Tab::Lists
            && let Some(id) = self.list_id()
        {
            self.edit(id, Edit::Rename(name), w, cx);
            return;
        }
        let items: Vec<_> = if self.lib.tab == Tab::Queue {
            self.lib
                .queue
                .iter()
                .map(|&i| entry(&s.tracks[i]))
                .collect()
        } else {
            vec![]
        };
        self.submit(json!({"name":name,"content":{"items":items}}), w, cx)
    }
    fn list_id(&self) -> Option<i64> {
        if self.lib.tab != Tab::Lists {
            return None;
        }
        self.lib.detail.as_ref()?.parse().ok()
    }
    pub fn edit(&mut self, id: i64, edit: Edit, w: &mut Window, cx: &mut Context<Self>) {
        let Some(s) = &self.session else { return };
        let Some(list) = s.playlists.iter().find(|l| l.id == id) else {
            return;
        };
        let mut body = serde_json::to_value(list).unwrap();
        let items = body["content"]["items"].as_array_mut().unwrap();
        match edit {
            Edit::Rename(name) => body["name"] = json!(name),
            Edit::Add(i) if list.manual() => items.push(entry(&s.tracks[i])),
            Edit::Remove(slot) if list.manual() => {
                let Some(i) = list.original_slot(s, slot) else {
                    return;
                };
                items.remove(i);
            }
            Edit::Move(from, to) if list.manual() => {
                let (Some(a), Some(b)) = (list.original_slot(s, from), list.original_slot(s, to))
                else {
                    return;
                };
                let item = items.remove(a);
                items.insert(b, item)
            }
            _ => return,
        }
        self.submit(body, w, cx)
    }
    fn submit(&mut self, body: Value, w: &mut Window, cx: &mut Context<Self>) {
        if self.lib.saving {
            return;
        }
        if !(1..=100).contains(&body["name"].as_str().unwrap_or("").trim().chars().count()) {
            self.message = "Введите название до 100 символов";
            cx.notify();
            return;
        }
        let create = body.get("id").is_none();
        let tab = self.lib.tab;
        let detail = self.lib.detail.clone();
        let api = self.session.as_ref().unwrap().api.clone();
        let epoch = self.epoch;
        self.lib.saving = true;
        self.message = "";
        cx.notify();
        let job = cx.background_spawn(async move { api.save_list(body) });
        cx.spawn_in(w, async move |view, cx| {
            let result = job.await;
            _ = view.update_in(cx, |v, w, cx| {
                if v.epoch != epoch {
                    return;
                }
                v.lib.saving = false;
                match result {
                    Ok(list) => {
                        let key = list.id.to_string();
                        let lists = &mut v.session.as_mut().unwrap().playlists;
                        if let Some(old) = lists.iter_mut().find(|l| l.id == list.id) {
                            *old = list
                        } else {
                            lists.insert(0, list)
                        }
                        if create && tab == v.lib.tab && detail == v.lib.detail {
                            v.navigate(Tab::Lists, Some(key), w, cx)
                        } else if v.lib.tab == Tab::Lists {
                            v.filter(cx)
                        }
                        v.message = "Плейлист сохранён";
                    }
                    Err(error) => v.message = error,
                }
                cx.notify()
            });
        })
        .detach();
    }
    pub fn play_next(&mut self, i: usize, cx: &mut Context<Self>) {
        let pos = if self.current.is_some() {
            self.lib.cursor + 1
        } else {
            0
        };
        self.lib.queue.insert(pos, i);
        self.lib.protected_until = self.lib.protected_until.saturating_add(1).max(pos);
        if self.current.is_none() {
            self.lib.cursor = 0;
            self.play(i, cx)
        } else {
            self.plan()
        }
        if self.lib.tab == Tab::Queue {
            self.filter(cx)
        }
        cx.notify()
    }
    pub fn move_slot(&mut self, from: usize, to: usize, cx: &mut Context<Self>) {
        if from == to || from.max(to) >= self.lib.queue.len() {
            return;
        }
        let current = self.lib.cursor;
        let item = self.lib.queue.remove(from);
        self.lib.queue.insert(to, item);
        self.lib.protected_until = self.lib.protected_until.max(from).max(to);
        self.lib.cursor = if current == from {
            to
        } else if from < current && current <= to {
            current - 1
        } else if to <= current && current < from {
            current + 1
        } else {
            current
        };
        self.plan();
        self.filter(cx)
    }
    pub fn track_actions(
        &self,
        item: Stateful<Div>,
        view: Entity<Self>,
        i: usize,
        slot: usize,
    ) -> AnyElement {
        let s = self.session.as_ref().unwrap();
        let list = self
            .list_id()
            .filter(|id| s.playlists.iter().any(|l| l.id == *id && l.manual()));
        let draggable = self.lib.tab == Tab::Queue || list.is_some();
        let title = s.tracks[i].title.clone();
        let accent = self.palette().4;
        let drop_target = view.clone();
        item.when(draggable, |el| {
            el.on_drag(Moving(slot), move |_, _, _, cx| {
                cx.new(|_| Preview(title.clone()))
            })
            .drag_over::<Moving>(move |el, _drag, _w, _cx| {
                el.border_t_2().border_color(rgb(accent))
            })
            .on_drop::<Moving>(move |drag, w, cx| {
                drop_target.update(cx, |v, cx| {
                    if let Some(id) = list {
                        v.edit(id, Edit::Move(drag.0, slot), w, cx)
                    } else {
                        v.move_slot(drag.0, slot, cx)
                    }
                })
            })
        })
        .context_menu(move |menu, w, cx| {
            let next = view.clone();
            let append = view.clone();
            let download = view.clone();
            let albums = view.clone();
            let artists = view.clone();
            let remove = view.clone();
            let lists = view.clone();
            let mut menu = menu
                .item(
                    Item::new("Играть следующим")
                        .on_click(move |_, _, cx| next.update(cx, |v, cx| v.play_next(i, cx))),
                )
                .item(
                    Item::new("В конец очереди")
                        .on_click(move |_, _, cx| append.update(cx, |v, cx| v.enqueue(i, cx))),
                )
                .separator()
                .item(Item::new("Открыть альбом").on_click(move |_, w, cx| {
                    albums.update(cx, |v, cx| {
                        let key = v.session.as_ref().unwrap().tracks[i].album_key();
                        v.navigate(Tab::Albums, Some(key), w, cx)
                    })
                }))
                .item(Item::new("Открыть исполнителя").on_click(move |_, w, cx| {
                    artists.update(cx, |v, cx| {
                        let key = v.session.as_ref().unwrap().tracks[i].credits()[0].0.clone();
                        v.navigate(Tab::Artists, Some(key), w, cx)
                    })
                }));
            let Some(s) = &view.read(cx).session else {
                return menu;
            };
            if !s.offline {
                menu = menu.item(Item::new("Сохранить офлайн").on_click(move |_, _, cx| {
                    download.update(cx, |v, cx| v.download_all(vec![i], cx))
                }));
                if s.playlists.iter().any(|p| p.manual()) {
                    menu = menu.submenu(
                        "Добавить в плейлист",
                        w,
                        cx,
                        move |mut sub, _, cx| {
                            if let Some(s) = &lists.read(cx).session {
                                for l in s.playlists.iter().filter(|l| l.manual()) {
                                    let id = l.id;
                                    let add = lists.clone();
                                    sub = sub.item(Item::new(l.name.clone()).on_click(
                                        move |_, w, cx| {
                                            add.update(cx, |v, cx| v.edit(id, Edit::Add(i), w, cx))
                                        },
                                    ));
                                }
                            }
                            sub
                        },
                    );
                }
            }
            if let Some(id) = list {
                menu = menu.item(Item::new("Убрать из плейлиста").on_click(move |_, w, cx| {
                    remove.update(cx, |v, cx| v.edit(id, Edit::Remove(slot), w, cx))
                }))
            }
            menu
        })
        .into_any_element()
    }
}

impl Desktop {
    pub fn refresh_lists(&mut self, win: &mut Window, cx: &mut Context<Self>) {
        if self.lib.saving {
            return;
        }
        self.lib.saving = true;
        let epoch = self.epoch;
        let api = self.session.as_ref().unwrap().api.clone();
        let job = cx.background_spawn(async move {
            api.get("playlists")
                .and_then(|r| r.json::<Vec<api::Playlist>>())
        });
        cx.spawn_in(win, async move |view, cx| {
            let result = job.await;
            _ = view.update_in(cx, |v, w, cx| {
                if v.epoch != epoch {
                    return;
                }
                v.lib.saving = false;
                if let Ok(lists) = result {
                    let selected = v
                        .list_id()
                        .and_then(|id| lists.iter().find(|l| l.id == id))
                        .map(|l| l.id.to_string());
                    v.session.as_mut().unwrap().playlists = lists;
                    v.message = "";
                    if v.lib.tab == Tab::Lists {
                        v.navigate(Tab::Lists, selected, w, cx)
                    }
                } else {
                    v.message = "Не удалось обновить плейлисты"
                }
                cx.notify()
            });
        })
        .detach();
        cx.notify()
    }
}
