use super::*;
use serde::{Deserialize, Serialize};
use std::{collections::HashMap, fs, path::PathBuf};

#[derive(Serialize, Deserialize)]
struct Queue {
    ids: Vec<String>,
    cursor: usize,
    elapsed: f64,
    repeat: u8,
    radio: Option<usize>,
    #[serde(default)]
    dates: bool,
}
impl Queue {
    fn path(s: &Session, offline: bool) -> PathBuf {
        storage::base(&s.api).join(if offline {
            "queue-offline.json"
        } else {
            "queue.json"
        })
    }
    fn read(s: &Session, offline: bool) -> Option<Self> {
        serde_json::from_slice(&fs::read(Self::path(s, offline)).ok()?).ok()
    }
    fn resolve(&self, tracks: &[api::Track]) -> (Vec<usize>, usize, f64) {
        let by_id: HashMap<_, _> = tracks
            .iter()
            .enumerate()
            .map(|(i, t)| (t.id.as_str(), i))
            .collect();
        let mut queue = vec![];
        let mut cursor = 0;
        let mut elapsed = 0.;
        for (slot, id) in self.ids.iter().enumerate() {
            if let Some(&i) = by_id.get(id.as_str()) {
                if slot < self.cursor {
                    cursor += 1
                }
                if slot == self.cursor && (0.0..tracks[i].duration).contains(&self.elapsed) {
                    elapsed = self.elapsed
                }
                queue.push(i);
            }
        }
        if cursor >= queue.len() {
            cursor = 0
        }
        (queue, cursor, elapsed)
    }
}
impl Desktop {
    pub fn restore_queue(&mut self, cx: &mut Context<Self>) {
        let Some(s) = self.session.as_mut() else {
            return;
        };
        let Some(snapshot) = Queue::read(s, s.offline).or_else(|| {
            if s.offline {
                Queue::read(s, false)
            } else {
                None
            }
        }) else {
            return;
        };
        if s.offline {
            s.profile.dates = snapshot.dates;
        }
        let (queue, cursor, elapsed) = snapshot.resolve(&s.tracks);
        let Some(&i) = queue.get(cursor) else { return };
        self.lib.protected_until = queue.len().saturating_sub(1);
        self.lib.queue = queue;
        self.lib.cursor = cursor;
        self.lib.repeat = snapshot.repeat.min(2);
        self.lib.radio = snapshot.radio.filter(|&n| n < radio::MODES.len());
        self.current = Some(i);
        self.elapsed = elapsed;
        self.status = 0;
        self.rate = if s.files.contains_key(&s.tracks[i].id) {
            0
        } else {
            160
        };
        self.pending_start = true;
        self.metadata(i, cx);
    }
    pub fn save_queue_state(&self) -> std::io::Result<()> {
        let Some(s) = self.session.as_ref() else {
            return Ok(());
        };
        let path = Queue::path(s, s.offline);
        let dir = path.parent().unwrap();
        let ids = self
            .lib
            .queue
            .iter()
            .map(|&i| s.tracks[i].id.clone())
            .collect();
        let cursor = if self.current.is_some() {
            self.lib.cursor
        } else {
            0
        };
        let snapshot = Queue {
            ids,
            cursor,
            elapsed: self.elapsed,
            repeat: self.lib.repeat,
            radio: self.lib.radio,
            dates: s.profile.dates,
        };
        fs::create_dir_all(dir)?;
        let file = tempfile::NamedTempFile::new_in(dir)?;
        serde_json::to_writer(file.as_file(), &snapshot)?;
        file.persist(path)?;
        Ok(())
    }
    pub fn forget_queue(&self) {
        if let Some(s) = &self.session {
            for offline in [true, false] {
                let _ = fs::remove_file(Queue::path(s, offline));
            }
        }
    }
    pub fn toggle_play(&mut self, cx: &mut Context<Self>) {
        if let Some(i) = self.current {
            if self.pending_start {
                self.start_at(i, self.elapsed, cx)
            } else {
                unsafe { sb_toggle() }
                self.tick(cx)
            }
        } else {
            self.step(1, cx)
        }
    }
    pub fn seek_to(&mut self, position: f64) {
        if let (Some(i), Some(s)) = (self.current, &self.session) {
            self.elapsed = position.clamp(0., s.tracks[i].duration.max(0.));
            if !self.pending_start {
                unsafe { sb_seek(self.elapsed) }
            }
        }
    }
}

#[::core::prelude::v1::test]
fn restores_occurrence_across_catalog_changes() {
    let tracks: Vec<api::Track> = serde_json::from_str(
        r#"[
      {"id":"b","artist":"","album":"","title":"","duration":30,"format":"opus"},
      {"id":"a","artist":"","album":"","title":"","duration":30,"format":"opus"}
    ]"#,
    )
    .unwrap();
    let mut snapshot = Queue {
        ids: ["a", "gone", "b", "a"].map(String::from).to_vec(),
        cursor: 3,
        elapsed: 12.5,
        repeat: 0,
        radio: None,
        dates: true,
    };
    assert_eq!(snapshot.resolve(&tracks), (vec![1, 0, 1], 2, 12.5));
    snapshot.cursor = 1;
    assert_eq!(snapshot.resolve(&tracks), (vec![1, 0, 1], 1, 0.));
    snapshot.cursor = 0;
    snapshot.elapsed = 300.;
    assert_eq!(snapshot.resolve(&tracks), (vec![1, 0, 1], 0, 0.));
    assert_eq!(snapshot.resolve(&[]), (vec![], 0, 0.));
}
