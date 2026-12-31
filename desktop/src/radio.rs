use super::*;
pub const MODES: [&str; 5] = [
    "Для меня",
    "Спокойнее",
    "Бодрее",
    "Незнакомое",
    "Давно не слушал",
];
use serde_json::json;
use sideb_recommendations::{Credit, Pick, Request, Track, Vector};
use time::OffsetDateTime;

impl From<&api::Track> for Track {
    fn from(t: &api::Track) -> Self {
        Self {
            id: t.id.clone(),
            recording: t.recording.clone(),
            artist: t.artist.clone(),
            artists: t.artists.as_ref().map(|list| {
                list.iter()
                    .map(|a| Credit {
                        key: a.key.clone(),
                        name: a.name.clone(),
                    })
                    .collect()
            }),
            album: t.album.clone(),
            album_key: t.album_key.clone(),
            original_album: t.original_album.clone(),
            group_artist: t.group_artist.clone(),
            album_artist: t.album_artist.clone(),
            release: t.release.clone(),
            genre: t.genre.clone(),
            energy: t.energy,
            ..Default::default()
        }
    }
}

#[derive(serde::Deserialize)]
struct Remote {
    id: String,
    reason: String,
    context: Vector,
    score: f64,
}

#[derive(serde::Deserialize)]
struct Mesh {
    remote: Vec<serde_json::Value>,
    order: Vec<String>,
}

fn server_picks(api: &api::Api, request: &Request) -> Option<Vec<Pick>> {
    let recent: Vec<_> = request.recent.iter().map(|t| &t.id).collect();
    let body = json!({"mode":request.mode, "seed":request.seed, "limit":request.limit,
        "change":request.change, "skipped":request.skipped, "current":request.current, "recent":recent, "discovery":request.discovery});
    let picks: Vec<Remote> = api
        .post("recommendations", &body)
        .ok()?
        .error_for_status()
        .ok()?
        .json()
        .ok()?;
    picks
        .into_iter()
        .map(|p| {
            let index = request.tracks.iter().position(|t| t.id == p.id)?;
            Some(Pick {
                index,
                reason: p.reason,
                context: p.context,
                score: p.score,
            })
        })
        .collect()
}

impl Desktop {
    pub fn feedback(&mut self, kind: &str, cx: &mut Context<Self>) {
        let (Some(i), Some(s)) = (self.current, self.session.as_mut()) else {
            return;
        };
        let t = &s.tracks[i];
        let seconds = self.lib.listened;
        if t.duration <= 0. || seconds <= 0. || self.pending_start {
            return;
        }
        let limits = sideb_recommendations::thresholds(t.duration);
        match kind {
            "heard" if seconds >= limits.heard && !self.lib.heard => self.lib.heard = true,
            "skip" if seconds < limits.skip => {}
            "finish" if seconds >= limits.finish => {}
            _ => return,
        }
        let context = self
            .lib
            .picks
            .get(&i)
            .filter(|_| kind == "finish")
            .map(|p| p.context);
        let now = OffsetDateTime::now_utc();
        let at = s
            .profile
            .dates
            .then_some((now.unix_timestamp_nanos() / 1_000_000) as u64);
        if let (Some(x), Some(r)) = (context, sideb_recommendations::reward(kind, None)) {
            s.profile.model.observe(x, r);
        }
        if kind != "skip" {
            let taste = s.profile.taste.entry(t.key().to_owned()).or_default();
            taste.heard = true;
            taste.last_heard = taste.last_heard.max(at);
            if kind == "finish" {
                self.lib.skipped.retain(|k| k != t.key());
                taste.plays = taste.plays.saturating_add(1);
            }
        }
        let item = at.map(|_| {
            json!({
                "id":t.id, "title":t.title, "album":t.album,
                "artist":t.artist, "recording":t.recording.as_deref().unwrap_or("")
            })
        });
        let body = json!({
            "id":uuid::Uuid::new_v4().to_string(), "kind":kind, "track":t.key(),
            "seconds":seconds,"year":now.year(),"at":at,"context":context,"item":item
        });
        if let Err(e) = storage::record(&storage::base(&s.api), &body) {
            eprintln!("SideB: {e}");
            self.message = "Не удалось сохранить прослушивание";
            cx.notify();
        } else if !s.offline {
            let api = s.api.clone();
            cx.background_spawn(async move { storage::flush_events(&api) })
                .detach();
        }
    }
    pub fn radio(&mut self, mode: usize, append: bool, cx: &mut Context<Self>) {
        self.mix(mode, append, false, cx)
    }
    pub fn redirect_wave(&mut self, cx: &mut Context<Self>) {
        self.mix(0, true, true, cx)
    }
    fn mix(&mut self, mode: usize, append: bool, change: bool, cx: &mut Context<Self>) {
        let Some(s) = &self.session else { return };
        if self.lib.mixing && !change {
            return;
        }
        let epoch = self.epoch;
        self.lib.radio_revision += 1;
        let revision = self.lib.radio_revision;
        let generation = self.lib.generation;
        let playing = self.status == 2;
        let recent = if change {
            let end = self.lib.cursor + 1;
            let keep = (s.tracks.len() / 2).clamp(2, 30);
            self.lib.queue[end.saturating_sub(keep)..end].to_vec()
        } else if append {
            let n = if mode == 3 {
                self.lib.queue.len()
            } else {
                30.min(
                    (s.tracks.len() / 2).max(self.lib.queue.len().saturating_sub(self.lib.cursor)),
                )
            };
            self.lib.queue[self.lib.queue.len().saturating_sub(n)..].to_vec()
        } else {
            vec![]
        };
        let mut request = Request {
            tracks: s.tracks.iter().map(Track::from).collect(),
            failed: s
                .tracks
                .iter()
                .filter(|t| t.mesh_version.is_some())
                .map(|t| t.id.clone())
                .collect(),
            current: self
                .current
                .filter(|_| append)
                .map(|i| s.tracks[i].id.clone()),
            profile: s.profile.clone(),
            mode,
            change,
            limit: 6,
            seed: rand::random(),
            discovery: self.lib.discovery,
            now: (OffsetDateTime::now_utc().unix_timestamp_nanos() / 1_000_000) as u64,
            ..Default::default()
        };
        if append {
            request.skipped.extend(self.lib.skipped.iter().cloned());
        }
        request.recent = recent.iter().map(|&i| request.tracks[i].clone()).collect();
        let mesh = self.lib.mesh_radio && !s.offline && !change;
        let seed = if mesh {
            self.current
                .or_else(|| s.tracks.iter().position(|t| s.liked(t)))
                .map(|i| s.tracks[i].id.clone())
        } else {
            None
        };
        let base = request.tracks.len();
        let api = s.api.clone();
        let offline = s.offline;
        self.lib.mixing = true;
        cx.notify();
        let job = cx.background_spawn(async move {
            let mut extra = Vec::new();
            if !api.local
                && !offline
                && !mesh
                && let Some(picks) = server_picks(&api, &request)
            {
                return (picks, extra, false);
            }
            let mut missed = false;
            if let Some(id) = seed {
                let mut url = api.root.clone();
                url.path_segments_mut()
                    .unwrap()
                    .pop_if_empty()
                    .extend(["siftmesh", "wave", &id]);
                if let Some(reply) = api
                    .get(url.as_str())
                    .ok()
                    .and_then(|r| r.json::<Mesh>().ok())
                {
                    request.mesh_order = reply.order;
                    for t in reply.remote.into_iter().filter_map(Self::mesh_item).take(6) {
                        if request.failed.remove(&t.id) {
                            continue;
                        }
                        if !request.tracks.iter().any(|a| a.id == t.id) {
                            request.tracks.push(Track::from(&t));
                            extra.push(t);
                        }
                    }
                } else {
                    missed = true;
                }
            }
            if !offline {
                request.sound = api.get("lab").ok().and_then(|r| r.json().ok());
            }
            (request.rank(), extra, missed)
        });
        cx.spawn(async move |view, cx| {
            let (mut result, extra, missed) = job.await;
            _ = view.update(cx, |v, cx| {
                if v.epoch != epoch {
                    return;
                }
                if v.lib.radio_revision != revision {
                    return;
                }
                v.lib.mixing = false;
                cx.notify();
                if change {
                    if v.lib.generation != generation || (playing && v.status == 0) {
                        return;
                    }
                    if v.lib.cursor < v.lib.protected_until || result.is_empty() {
                        v.advance(1, cx);
                        return;
                    }
                    v.lib.queue.truncate(v.lib.cursor + 1);
                }
                let tracks = &mut v.session.as_mut().unwrap().tracks;
                for pick in &mut result {
                    if pick.index >= base {
                        let t = &extra[pick.index - base];
                        pick.index =
                            tracks.iter().position(|a| a.id == t.id).unwrap_or_else(|| {
                                tracks.push(t.clone());
                                tracks.len() - 1
                            });
                        pick.reason = format!("SiftMesh · {}", pick.reason);
                    }
                }
                let picks: Vec<_> = result.iter().map(|p| p.index).collect();
                if !append && !picks.is_empty() {
                    v.lib.picks.clear();
                    v.lib.skipped.clear();
                    v.lib.previous_quick_skip = false;
                }
                v.lib.picks.extend(result.into_iter().map(|p| (p.index, p)));
                if picks.is_empty() {
                    if append {
                        v.lib.radio = None
                    } else {
                        v.message = "Нет треков для этого режима"
                    }
                    return;
                }
                v.lib.radio = Some(mode);
                if append {
                    v.lib.queue.extend(picks);
                    if change {
                        v.advance(1, cx);
                    }
                } else {
                    v.lib.protected_until = 0;
                    v.lib.queue = picks;
                    v.lib.cursor = 0;
                    v.play(v.lib.queue[0], cx);
                }
                if missed {
                    v.message = "SiftMesh недоступен · играем из медиатеки";
                }
                if v.lib.tab == Tab::Queue {
                    v.filter(cx)
                }
            });
        })
        .detach();
    }
    pub fn end_radio(&mut self) {
        self.lib.picks.clear();
        self.lib.skipped.clear();
        self.lib.radio_revision += 1;
        self.lib.mixing = false;
        self.lib.previous_quick_skip = false;
        self.lib.radio = None;
    }
}
