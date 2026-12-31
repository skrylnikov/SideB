use super::*;
use serde::{Deserialize, Serialize};
use std::sync::RwLock;

#[derive(Clone, Debug, Serialize, Deserialize)]
pub(super) struct Stage {
    pub format: String,
    pub rate: u32,
}
impl Stage {
    // Conservative selection tiers, not a perceptual equivalence measurement.
    pub fn tier(&self) -> u32 {
        match self.format.as_str() {
            "flac" => 10000,
            "mp3" => (self.rate / 2).min(160),
            "m4a" => (self.rate * 2 / 3).min(160),
            _ => self.rate.min(9999),
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub(super) struct Variant {
    #[serde(default)]
    pub parents: Vec<Stage>,
    pub hash: String,
    pub index: usize,
    pub format: String,
    pub rate: u32,
    pub bytes: usize,
    pub original: bool,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
pub(super) struct Offer {
    pub title: String,
    pub variants: Vec<Variant>,
}
static SPEED: LazyLock<RwLock<HashMap<String, f64>>> = LazyLock::new(Default::default);
pub(super) fn measured(hash: &str, bytes: usize, seconds: f64) {
    let mut speed = SPEED.write().unwrap();
    if speed.len() >= 1024 {
        speed.clear()
    }
    speed.insert(hash.into(), bytes as f64 / seconds.max(0.01));
}
impl Variant {
    // v2 signs only the torrent hash and file index. The verified torrent
    // metadata supplies size and format. Never accept this sentinel from v3.
    pub fn legacy(&self) -> bool {
        self.bytes == 0 && self.format == "auto"
    }

    pub fn path_for_key(&self, root: &Path, key: &str) -> Option<PathBuf> {
        if self.legacy() {
            FORMATS
                .iter()
                .map(|ext| root.join(format!("{key}.{ext}")))
                .find(|path| path.is_file())
        } else {
            Some(root.join(format!("{key}.{}", self.format)))
        }
    }

    pub fn version(&self) -> String {
        format!("{}-{}", self.hash, self.index)
    }
    pub fn name(&self) -> String {
        format!("{:04}.{}", self.index, self.format)
    }
    pub fn lineage(&self) -> Vec<Stage> {
        let mut history = self.parents.clone();
        history.push(Stage {
            format: self.format.clone(),
            rate: self.rate,
        });
        history
    }
    pub fn repeated(&self) -> bool {
        self.parents.iter().any(|p| p.format != "flac")
    }
    pub fn quality(&self) -> u32 {
        self.lineage()
            .iter()
            .map(Stage::tier)
            .min()
            .unwrap_or_default()
    }
    pub fn key(&self, id: &str) -> String {
        format!("{id}-{}", self.version())
    }
    pub fn cached(&self, root: &Path, id: &str) -> bool {
        self.path_for_key(root, &self.key(id))
            .and_then(|path| path.metadata().ok())
            .is_some_and(|m| self.valid_size(m.len() as usize))
    }
    pub fn valid_size(&self, length: usize) -> bool {
        (1..=TRACK).contains(&length) && (self.legacy() || length == self.bytes)
    }
}
impl Offer {
    pub fn parse(hit: &Value) -> Option<Self> {
        let f = &hit["fields"];
        let mut variants = Vec::new();
        for field in std::iter::once(f).chain(hit["alternatives"].as_array().into_iter().flatten())
        {
            if field.get("variants").is_none()
                && let (Some(hash), Some(index)) =
                    (field["btmh"].as_str(), field["file_index"].as_u64())
                && valid_hash(hash)
                && index < 256
            {
                variants.push(Variant {
                    parents: vec![],
                    hash: hash.into(),
                    index: index as usize,
                    format: "auto".into(),
                    rate: 0,
                    bytes: 0,
                    original: true,
                });
                continue;
            }
            let Some(raw) = field["variants"].as_str().filter(|s| s.len() <= 4096) else {
                continue;
            };
            let Ok(list) = serde_json::from_str::<Vec<Variant>>(raw) else {
                continue;
            };
            for v in list {
                if valid_hash(&v.hash)
                    && v.index < 256
                    && FORMATS.contains(&v.format.as_str())
                    && v.rate <= 10000
                    && v.parents.len() <= 8
                    && v.parents
                        .iter()
                        .all(|p| FORMATS.contains(&p.format.as_str()) && p.rate <= 10000)
                    && (!v.original || v.parents.is_empty())
                    && (1..=TRACK).contains(&v.bytes)
                {
                    variants.push(v)
                }
            }
        }
        (!variants.is_empty()).then(|| Self {
            title: f["title"].as_str().unwrap_or_default().into(),
            variants,
        })
    }
    pub fn version(&self) -> String {
        self.variants[0].version()
    }
    pub fn ranked(&self, root: &Path, id: &str, rate: u16, faster: bool) -> Vec<Variant> {
        let mut list = self.variants.clone();
        let speed = SPEED.read().unwrap();
        list.sort_by_key(|v| {
            let q = v.quality();
            let passes = if rate == 0 {
                v.original
            } else {
                q >= rate as u32
            };
            let cost = if faster && v.cached(root, id) {
                0
            } else if v.legacy() {
                TRACK as u64
            } else if faster {
                (v.bytes as f64 * 1000. / speed.get(&v.hash).copied().unwrap_or(500_000.)) as u64
                    + 1
            } else {
                v.bytes as u64
            };
            (
                !passes,
                if passes { 0 } else { 10000 - q },
                rate >= 128 && v.repeated(),
                cost,
            )
        });
        list
    }
}
