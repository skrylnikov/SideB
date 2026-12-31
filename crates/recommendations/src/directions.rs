use super::*;

// Keep examples rather than averaging dissimilar recordings into a single vector.
struct Example<'a> {
    track: &'a Track,
    features: Features,
    sound: HashMap<&'a str, f64>,
}
impl<'a> Example<'a> {
    fn new(index: Option<&'a Index>, t: &'a Track, f: &Features) -> Self {
        let mut sound = neighbours(index, &[t], "CLAP Music");
        for (id, v) in neighbours(index, &[t], "DSP") {
            sound
                .entry(id)
                .and_modify(|s| *s = s.max(0.8 * v))
                .or_insert(0.8 * v);
        }
        Self {
            track: t,
            features: f.clone(),
            sound,
        }
    }
    fn similarity(&self, t: &Track, f: &Features) -> f64 {
        if self.track.key() == t.key() {
            return 1.;
        }
        let mut score = self.sound.get(t.id.as_str()).copied().unwrap_or_default();
        if self.features.overlaps(f) {
            score = score.max(0.75);
        }
        if self.features.album == f.album {
            score = score.max(0.6);
        }
        if let Some((a, b)) = self.track.local_sound.as_ref().zip(t.local_sound.as_ref()) {
            score = score.max(
                (1. - (a.loudness - b.loudness).abs()
                    - (a.brightness - b.brightness).abs()
                    - (a.pulse - b.pulse).abs())
                .max(0.),
            );
        }
        let energy = self
            .track
            .energy
            .zip(t.energy)
            .map_or(0., |(a, b)| (1. - (a - b).abs() * 3.).max(0.));
        if self.features.genres.iter().any(|g| f.genres.contains(g)) {
            score = score.max(0.38 + 0.2 * energy);
        }
        score.max(0.12 * energy)
    }
}
#[derive(Default)]
struct Direction<'a> {
    examples: Vec<Example<'a>>,
    relevance: f64,
}
impl Direction<'_> {
    fn similarity(&self, t: &Track, f: &Features) -> f64 {
        self.examples
            .iter()
            .map(|e| e.similarity(t, f))
            .fold(0., f64::max)
    }
}
pub(super) struct Directions<'a> {
    groups: Vec<Direction<'a>>,
    rejected: Direction<'a>,
}
impl<'a> Directions<'a> {
    pub fn build(
        q: &'a Request,
        tracks: &'a [Track],
        sound: Option<&'a Index>,
        features: &'a [Features],
        played: &'a [Track],
        mut positives: Vec<usize>,
    ) -> Self {
        let mut groups = Vec::<Direction>::new();
        let mut rejected = Direction::default();
        if q.change {
            for t in played.iter().rev().take(2) {
                rejected
                    .examples
                    .push(Example::new(sound, t, &Features::new(t)));
            }
        }
        if q.mode != 0 || q.anchor.is_some() || q.target_energy.is_some() || positives.len() < 2 {
            return Self { groups, rejected };
        }
        positives.sort_by_key(|&i| {
            let p = &q.profile.taste[tracks[i].key()];
            std::cmp::Reverse((p.liked, p.plays.min(10), p.last_heard))
        });
        // Bound both the number of neighbour rows read and the cost per candidate.
        for i in positives.into_iter().take(128) {
            let t = &tracks[i];
            let f = &features[i];
            let nearest = groups
                .iter()
                .enumerate()
                .map(|(i, g)| (i, g.similarity(t, f)))
                .filter(|&(_, s)| s >= 0.5)
                .max_by(|a, b| a.1.total_cmp(&b.1));
            let g = if let Some((j, _)) = nearest {
                &mut groups[j]
            } else if groups.len() < 8 {
                groups.push(Direction::default());
                groups.last_mut().unwrap()
            } else {
                continue;
            };
            if g.examples.len() >= 3 {
                continue;
            }
            g.examples.push(Example::new(sound, t, f));
        }
        let session: Vec<_> = played
            .iter()
            .rev()
            .take(2)
            .filter(|t| q.change || !q.skipped.contains(t.key()))
            .map(|t| (t, Features::new(t)))
            .collect();
        for group in &mut groups {
            group.relevance = session
                .iter()
                .enumerate()
                .map(|(i, (t, f))| {
                    group.similarity(t, f) * if i == 0 || q.change { 1. } else { 0.45 }
                })
                .fold(0., f64::max);
        }
        Self { groups, rejected }
    }
    pub fn boost(&self, t: &Track, f: &Features, change: bool) -> f64 {
        let mut affinity = 0.0_f64;
        let mut avoid = self.rejected.similarity(t, f);
        for g in &self.groups {
            let similarity = g.similarity(t, f);
            if change {
                affinity = affinity.max(similarity * (1. - g.relevance));
                avoid = avoid.max(similarity * g.relevance);
            } else {
                affinity = affinity.max(similarity * 0.5 * g.relevance);
            }
        }
        if change { affinity - avoid } else { affinity }
    }
}
