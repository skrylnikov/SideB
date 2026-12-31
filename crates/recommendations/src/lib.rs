use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
#[cfg(feature = "bridge")]
mod bridge;
mod directions;
pub type Vector = [f64; 7];
#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct Model {
    pub inverse: [Vector; 7],
    pub weights: Vector,
    #[serde(default)]
    pub count: u64,
}
impl Default for Model {
    fn default() -> Self {
        let mut inverse = [[0.; 7]; 7];
        for (i, row) in inverse.iter_mut().enumerate() {
            row[i] = 0.125;
        }
        Self {
            inverse,
            weights: [0.25, 0.2, 0.2, 0.15, 0.1, 0.1, 0.],
            count: 0,
        }
    }
}
impl Model {
    // Recursive least squares with a ridge prior. The intercept absorbs baseline completion rates.
    pub fn observe(&mut self, x: Vector, reward: f64) {
        let dot = |a: Vector| a.iter().zip(x).map(|(i, j)| i * j).sum::<f64>();
        let v = self.inverse.map(dot);
        let denominator = 1. + dot(v);
        if !denominator.is_finite() || denominator <= 0. {
            return;
        }
        let residual = reward - dot(self.weights);
        for i in 0..7 {
            self.weights[i] += v[i] * residual / denominator;
            for j in 0..7 {
                self.inverse[i][j] -= v[i] * v[j] / denominator;
            }
        }
        self.count = self.count.saturating_add(1);
    }
}
#[derive(Default, Serialize, Deserialize, Clone)]
#[serde(default, rename_all = "camelCase")]
pub struct Taste {
    pub liked: bool,
    pub hidden: bool,
    pub heard: bool,
    pub plays: u64,
    pub year: u32,
    pub yearly: u64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub last_heard: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub snoozed_until: Option<u64>,
}

#[derive(Serialize)]
pub struct Thresholds {
    pub skip: f64,
    pub heard: f64,
    pub finish: f64,
}

pub fn thresholds(duration: f64) -> Thresholds {
    let half = duration.max(0.) / 2.;
    Thresholds {
        skip: half.min(20.),
        heard: half.min(30.),
        finish: (duration * 0.7).max(1.),
    }
}

pub fn reward(kind: &str, value: Option<bool>) -> Option<f64> {
    match kind {
        "like" if value == Some(true) => Some(1.0),
        "hide" if value == Some(true) => Some(-1.0),
        "finish" => Some(0.65),
        _ => None,
    }
}
impl Model {
    pub fn score(&self, x: Vector) -> f64 {
        let dot = |a: Vector| a.iter().zip(x).map(|(i, j)| i * j).sum::<f64>();
        dot(self.weights) + 0.22 * dot(self.inverse.map(dot)).max(0.).sqrt()
    }
}

#[derive(Default, Deserialize, Clone)]
#[serde(default, rename_all = "camelCase")]
pub struct Profile {
    pub dates: bool,
    pub taste: BTreeMap<String, Taste>,
    pub model: Model,
    pub less_artists: BTreeMap<String, String>,
    pub albums: BTreeSet<String>,
}

#[derive(Deserialize, Clone, Default)]
#[serde(default, rename_all = "camelCase")]
pub struct Track {
    pub id: String,
    pub recording: Option<String>,
    pub artist: String,
    pub artists: Option<Vec<Credit>>,
    pub artist_ids: Option<String>,
    pub album: String,
    pub album_artist: Option<String>,
    pub release: Option<String>,
    pub genre: Option<String>,
    pub energy: Option<f64>,
    pub local_sound: Option<Sound>,
    pub album_key: Option<String>,
    pub original_album: Option<String>,
    pub group_artist: Option<String>,
}
#[derive(Deserialize, Clone)]
pub struct Credit {
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub key: String,
}
#[derive(Deserialize, Clone)]
pub struct Sound {
    pub loudness: f64,
    pub brightness: f64,
    pub pulse: f64,
}
#[derive(Deserialize, Default)]
pub struct Index {
    pub ids: Vec<String>,
    pub rankings: HashMap<String, Vec<Vec<i32>>>,
}
impl Track {
    pub fn key(&self) -> &str {
        self.recording
            .as_deref()
            .filter(|v| !v.is_empty())
            .unwrap_or(&self.id)
    }
    // Favorites predate edition keys and must survive automatic metadata changes.
    fn favorite_album(&self) -> String {
        if let Some(key) = self
            .original_album
            .as_ref()
            .or(self.release.as_ref())
            .filter(|k| !k.is_empty())
        {
            return key.clone();
        }
        let owner = self
            .group_artist
            .as_deref()
            .filter(|v| !v.is_empty())
            .or(self.album_artist.as_deref().filter(|v| !v.is_empty()))
            .unwrap_or(&self.artist);
        let title = if self.album.is_empty() {
            &self.id
        } else {
            &self.album
        };
        serde_json::to_string(&(owner, title)).unwrap()
    }
    fn album(&self) -> String {
        self.album_key
            .clone()
            .or_else(|| self.release.clone().filter(|s| !s.is_empty()))
            .unwrap_or_else(|| {
                format!(
                    "{}\u{1f}{}",
                    self.album_artist
                        .as_deref()
                        .filter(|a| !a.is_empty())
                        .unwrap_or(&self.artist),
                    if self.album.is_empty() {
                        &self.id
                    } else {
                        &self.album
                    }
                )
            })
    }
    fn artists(&self) -> Vec<String> {
        let mut keys = if let Some(list) = self.artists.as_ref().filter(|a| !a.is_empty()) {
            list.iter()
                .map(|a| {
                    if a.key.is_empty() {
                        a.name.to_lowercase()
                    } else {
                        a.key.clone()
                    }
                })
                .collect()
        } else if let Some(ids) = self.artist_ids.as_deref().filter(|v| !v.is_empty()) {
            tokens(ids).collect()
        } else {
            vec![self.artist.trim().to_lowercase()]
        };
        keys.retain(|a| {
            !matches!(
                a.rsplit(':').next(),
                None | Some("" | "various artists" | "89ad4ac3-39f7-470e-963a-56509c546377")
            )
        });
        keys
    }
}
fn tokens(value: &str) -> impl Iterator<Item = String> {
    value
        .split([',', ';'])
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_lowercase)
}
#[derive(Deserialize, Default)]
#[serde(default, rename_all = "camelCase")]
pub struct Request {
    pub tracks: Vec<Track>,
    // The queue tail excludes repeats. Only tracks through current inform session energy.
    pub recent: Vec<Track>,
    pub current: Option<String>,
    pub profile: Profile,
    pub mode: usize,
    pub limit: usize,
    pub now: u64,
    pub seed: u32,
    pub anchor: Option<Track>,
    pub station_artist: Option<String>,
    pub start_station: bool,
    pub discovery: Option<u8>,
    pub target_energy: Option<f64>,
    pub change: bool,
    pub initial_artists: BTreeSet<String>,
    pub mesh_order: Vec<String>,
    pub excluded: HashSet<String>,
    pub failed: HashSet<String>,
    pub skipped: HashSet<String>,
    pub discovered: HashSet<String>,
    pub allow_repeats: bool,
    pub sound: Option<Index>,
}
#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct Pick {
    pub index: usize,
    pub reason: String,
    pub context: Vector,
    pub score: f64,
}
const DAY: u64 = 86_400_000;

#[derive(Clone)]
struct Features {
    artists: Vec<String>,
    genres: Vec<String>,
    album: String,
}
impl Features {
    fn new(t: &Track) -> Self {
        Self {
            artists: t.artists(),
            genres: tokens(t.genre.as_deref().unwrap_or("")).collect(),
            album: t.album(),
        }
    }
    fn overlaps(&self, other: &Self) -> bool {
        self.artists.iter().any(|a| other.artists.contains(a))
    }
}
fn neighbours<'a>(
    sound: Option<&'a Index>,
    anchors: &[&Track],
    method: &str,
) -> HashMap<&'a str, f64> {
    let mut scores = HashMap::<&str, f64>::new();
    if let Some(index) = sound
        && let Some(rows) = index.rankings.get(method)
    {
        for seed in anchors {
            let Some(i) = index.ids.iter().position(|v| v == &seed.id) else {
                continue;
            };
            if let Some(row) = rows.get(i) {
                for (rank, &j) in row.iter().enumerate() {
                    if let Some(id) = index.ids.get(j as usize)
                        && j as usize != i
                    {
                        let value = 1. / (1. + rank as f64 / 12.);
                        scores
                            .entry(id)
                            .and_modify(|s| *s = s.max(value))
                            .or_insert(value);
                    }
                }
            }
        }
    }
    scores
}
impl Request {
    pub fn rank(&self) -> Vec<Pick> {
        self.rank_with(&self.tracks, self.sound.as_ref())
    }

    pub fn rank_with(&self, tracks: &[Track], sound: Option<&Index>) -> Vec<Pick> {
        if self.mode > 4 || self.limit == 0 {
            return vec![];
        }
        let mut state = u64::from(self.seed);
        let mut random = || {
            state = state
                .wrapping_mul(6364136223846793005)
                .wrapping_add(1442695040888963407);
            (state >> 32) as f64 / 4294967296.
        };
        let p = &self.profile;
        let empty = Taste::default();
        let taste = |t: &Track| p.taste.get(t.key()).unwrap_or(&empty);
        let available = |t: &Track| {
            !t.id.is_empty() && !taste(t).hidden && taste(t).snoozed_until.unwrap_or(0) <= self.now
        };
        let features: Vec<_> = tracks.iter().map(Features::new).collect();
        let mut known = HashSet::new();
        let mut liked = HashSet::new();
        let mut genres = HashSet::new();
        let mut counts = HashMap::new();
        let mut positives = Vec::new();
        let mut stars = Vec::new();
        let mut starters = BTreeMap::new();
        let mut history = Vec::new();
        let mut seen = HashSet::new();
        for (i, (t, f)) in tracks.iter().zip(&features).enumerate() {
            if !available(t) || !seen.insert(t.key()) {
                continue;
            }
            let a = taste(t);
            if (a.liked || a.plays >= 2)
                && !f.artists.iter().any(|k| p.less_artists.contains_key(k))
            {
                positives.push(i);
            }
            if a.liked || a.heard || a.plays > 0 {
                known.extend(f.artists.iter());
                history.push(t);
            }
            if a.liked {
                liked.extend(f.artists.iter());
                genres.extend(f.genres.iter());
                stars.push(t);
            }
            for g in &f.genres {
                *counts.entry(g).or_insert(0usize) += 1;
            }
            if !self.initial_artists.is_empty() {
                for name in
                    std::iter::once(&t.artist).chain(t.artists.iter().flatten().map(|c| &c.name))
                {
                    if self.initial_artists.contains(name) {
                        starters.entry(name).or_insert(t);
                        liked.extend(f.artists.iter());
                        known.extend(f.artists.iter());
                    }
                }
            }
        }
        let onboarding = history.is_empty()
            && self.recent.is_empty()
            && self.anchor.is_none()
            && !starters.is_empty();
        let pool = if !stars.is_empty() { &stars } else { &history };
        let played = self
            .current
            .as_ref()
            .and_then(|id| self.recent.iter().rposition(|t| t.id == *id))
            .map_or(self.recent.as_slice(), |i| &self.recent[..=i]);
        let directions =
            directions::Directions::build(self, tracks, sound, &features, played, positives);
        let skipped = |t: &Track| self.skipped.contains(t.key());
        let base = if self.change {
            None
        } else {
            self.anchor
                .as_ref()
                .or_else(|| played.iter().rev().take(2).find(|t| !skipped(t)))
                .or_else(|| {
                    pool.get((random() * pool.len() as f64) as usize)
                        .copied()
                        .filter(|t| !skipped(t))
                })
        };
        let anchors: Vec<_> = if onboarding {
            starters.values().copied().collect()
        } else {
            base.into_iter().collect()
        };
        let mut clap = neighbours(sound, &anchors, "CLAP Music");
        if !self.change
            && !self.mesh_order.is_empty()
            && self.anchor.is_none()
            && !played.last().is_some_and(skipped)
        {
            for (i, key) in self.mesh_order.iter().enumerate() {
                clap.insert(key, 1. / (1. + i as f64 / 12.));
            }
        }
        let dsp = neighbours(sound, &anchors, "DSP");
        let mut focus = base.map(Features::new);
        if let (Some(key), Some(f)) = (&self.station_artist, &mut focus) {
            f.artists = vec![key.clone()];
        }
        let ages: HashMap<_, _> = self
            .recent
            .iter()
            .enumerate()
            .map(|(i, t)| (t.key(), self.recent.len() - i))
            .collect();
        let energies: Vec<_> = played
            .iter()
            .rev()
            .take(3)
            .filter(|t| self.change || !skipped(t))
            .filter_map(|t| t.energy)
            .collect();
        let target = self.target_energy.or_else(|| {
            if energies.is_empty() {
                base.and_then(|t| t.energy)
            } else {
                Some(energies.iter().sum::<f64>() / energies.len() as f64)
            }
        });
        let mut ranked = Vec::new();
        seen.clear();
        for (index, (t, f)) in tracks.iter().zip(&features).enumerate() {
            let key = t.key();
            let a = taste(t);
            let gap = ages.get(key).copied().unwrap_or(0);
            let novel = !a.heard && !a.liked && a.plays == 0 && gap == 0;
            let age = a.last_heard.map(|n| self.now.saturating_sub(n));
            if !available(t)
                || self.failed.contains(&t.id)
                || self.excluded.contains(key)
                || gap == 1
                || gap > 0 && !self.allow_repeats
                || self.mode == 3 && (!novel || self.discovered.contains(key))
                || self.mode == 4 && age.unwrap_or(0) < 7 * DAY
                || !seen.insert(key)
            {
                continue;
            }
            let mut affinity =
                if a.liked || (!p.albums.is_empty() && p.albums.contains(&t.favorite_album())) {
                    1.0
                } else {
                    (a.plays as f64 * 0.2).min(0.8)
                };
            let mut metadata = if focus.as_ref().is_some_and(|b| f.overlaps(b)) {
                1.0_f64
            } else {
                0.
            };
            if f.artists.iter().any(|k| liked.contains(k)) {
                affinity = affinity.max(0.7);
            }
            for g in &f.genres {
                let rarity = 1. - counts.get(g).copied().unwrap_or(0) as f64 / tracks.len() as f64;
                if genres.contains(g) {
                    affinity = affinity.max(0.5 * rarity);
                }
                if focus.as_ref().is_some_and(|b| b.genres.contains(g)) {
                    metadata = metadata.max(0.65 * rarity);
                }
            }
            let energy = t
                .energy
                .zip(target)
                .map(|(e, b)| {
                    let d = ((e - b).abs() * 3.).min(1.);
                    1. - d
                })
                .unwrap_or_default();
            let local = base
                .and_then(|b| b.local_sound.as_ref())
                .zip(t.local_sound.as_ref())
                .map(|(x, y)| {
                    (1. - (x.loudness - y.loudness).abs()
                        - (x.brightness - y.brightness).abs()
                        - (x.pulse - y.pulse).abs())
                    .max(0.)
                })
                .unwrap_or_default();
            let x = [
                clap.get(t.id.as_str()).copied().unwrap_or_default(),
                dsp.get(t.id.as_str()).copied().unwrap_or(local),
                affinity,
                energy,
                metadata,
                novel as u8 as f64,
                1.,
            ];
            let mut score = p.model.score(x) + random() * 0.04;
            let mut reason = "Из вашей коллекции";
            let mut top = 0.;
            for (i, label) in [
                "Похожая атмосфера",
                "Похожее звучание",
                "По вашим предпочтениям",
                "Близкая энергия",
                "Общий исполнитель или жанр",
                "Ещё не слушали",
            ]
            .iter()
            .enumerate()
            {
                let value = x[i] * p.model.weights[i];
                if value > top {
                    reason = label;
                    top = value;
                }
            }
            let boost = directions.boost(t, f, self.change);
            score += boost;
            if boost > top && !a.liked {
                reason = "Похоже на музыку, которую вы любите";
            }
            if self.change {
                if t.energy.is_some() && target.is_some() {
                    score += (1. - energy) * 0.45;
                }
                reason = "Смена направления";
            } else if self.anchor.is_some() {
                let proximity = x[0].max(x[1]).max(metadata * 0.6);
                score += 1.35 * proximity;
                if proximity > 0. {
                    reason = "Похоже на выбранную музыку";
                }
                if self.start_station
                    && self.recent.is_empty()
                    && base.is_some_and(|b| b.key() == key)
                {
                    score += 10.;
                    reason = "Начало радио";
                }
            } else if self.mode == 4 {
                score += (age.unwrap_or(0) as f64 / (90 * DAY) as f64).min(1.);
                reason = "Давно не слушали";
            } else if self.target_energy.is_some() || matches!(self.mode, 1 | 2) {
                score += t
                    .energy
                    .map(|e| {
                        if self.target_energy.is_some() {
                            1.5 * energy
                        } else if self.mode == 1 {
                            3. * (1. - e)
                        } else {
                            3. * e
                        }
                    })
                    .unwrap_or(-1.);
                if t.energy.is_some() {
                    reason = if self.target_energy.is_some() {
                        "В том же настроении"
                    } else if self.mode == 1 {
                        "Спокойное звучание"
                    } else {
                        "Энергичное звучание"
                    };
                }
            } else if onboarding && anchors.iter().any(|b| b.key() == key) {
                score += 1.;
                reason = "Любимый исполнитель";
            }
            if let Some(ms) = age {
                score -= 1.5 * (1. - ms as f64 / DAY as f64).max(0.);
            }
            if gap > 0 {
                score -= 30. + 20. / gap as f64;
            }
            if self.skipped.contains(key) {
                score -= 4.;
            }
            if f.artists.iter().any(|a| p.less_artists.contains_key(a)) {
                score -= 2.;
            }
            let fresh = if f.artists.is_empty() {
                novel
            } else {
                novel && f.artists.iter().all(|k| !known.contains(k))
            };
            ranked.push((
                Pick {
                    index,
                    reason: reason.into(),
                    context: x,
                    score,
                },
                fresh,
            ));
        }
        let mut last: Vec<_> = self
            .recent
            .iter()
            .rev()
            .take(3)
            .rev()
            .map(Features::new)
            .collect();
        let quota = self
            .discovery
            .filter(|_| self.anchor.is_none() && self.mode == 0);
        let offset = if self.limit == 1 { random() } else { 0.5 };
        let mut discoveries = 0;
        let mut result = Vec::new();
        while result.len() < self.limit.min(100) && !ranked.is_empty() {
            let want = quota.map(|q| {
                discoveries
                    < ((result.len() + 1) as f64 * f64::from(q.min(100)) / 100. + offset) as usize
            });
            let mut best = 0;
            let mut max = f64::NEG_INFINITY;
            for (i, (pick, fresh)) in ranked.iter().enumerate() {
                let f = &features[pick.index];
                let mut value = pick.score;
                if want.is_some_and(|w| w != *fresh) {
                    value -= 5.;
                }
                if last.iter().rev().take(3).any(|l| l.album == f.album) {
                    value -= if self.change { 1.5 } else { 0.55 };
                }
                if last.iter().rev().take(2).any(|l| f.overlaps(l)) {
                    value -= 0.35;
                }
                if value > max {
                    max = value;
                    best = i;
                }
            }
            let (mut pick, fresh) = ranked.swap_remove(best);
            if fresh {
                discoveries += 1;
            }
            pick.score = max;
            last.push(Features::new(&tracks[pick.index]));
            result.push(pick);
        }
        result
    }
}

#[cfg(test)]
mod tests;
