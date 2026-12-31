use super::{AppContext, CString, Context, Desktop, api, c_char};
use api::{Api, Track};
#[cfg(any(test, feature = "smoke"))]
use reqwest::Url;
#[cfg(not(feature = "smoke"))]
use security_framework::passwords::{
    delete_generic_password, get_generic_password, set_generic_password,
};
use sha2::{Digest, Sha256};
use std::fs;
use std::path::{Path, PathBuf};
use std::time::Duration;
#[cfg(all(not(feature = "smoke"), not(test)))]
const SERVICE: &str = "dev.dskr.sideb.desktop.session";
#[cfg(all(test, not(feature = "smoke")))]
const SERVICE: &str = "dev.dskr.sideb.desktop.tests.keychain";
#[cfg(all(test, not(feature = "smoke")))]
#[test]
#[ignore = "uses a temporary entry in the login keychain"]
fn keychain_roundtrip() {
    let api = Api {
        local: false,
        client: reqwest::blocking::Client::new(),
        root: Url::parse("http://127.0.0.1:1/api/").unwrap(),
        token: uuid::Uuid::new_v4().to_string(),
    };
    assert!(remember(&api));
    let restored = saved();
    assert!(forget());
    assert!(saved().is_none());
    assert_eq!(restored, Some((api.root.to_string(), api.token)));
}
#[cfg(not(feature = "smoke"))]
pub fn remember(api: &Api) -> bool {
    let bytes = serde_json::to_vec(&(api.root.as_str(), &api.token)).unwrap();
    set_generic_password(SERVICE, "active", &bytes).is_ok()
}
#[cfg(not(feature = "smoke"))]
pub fn saved() -> Option<(String, String)> {
    let data = get_generic_password(SERVICE, "active").ok()?;
    serde_json::from_slice(&data).ok()
}
#[cfg(not(feature = "smoke"))]
pub fn forget() -> bool {
    delete_generic_password(SERVICE, "active").map_or_else(|e| e.code() == -25300, |_| true)
}
#[cfg(feature = "smoke")]
static TEST_LOGIN: std::sync::Mutex<Option<(String, String)>> = std::sync::Mutex::new(None);
#[cfg(feature = "smoke")]
pub fn remember(api: &Api) -> bool {
    *TEST_LOGIN.lock().unwrap() = Some((api.root.to_string(), api.token.clone()));
    true
}
#[cfg(feature = "smoke")]
pub fn forget() -> bool {
    *TEST_LOGIN.lock().unwrap() = None;
    true
}
#[cfg(feature = "smoke")]
pub fn saved() -> Option<(String, String)> {
    TEST_LOGIN.lock().unwrap().clone()
}
fn key(text: &str) -> String {
    format!("{:x}", Sha256::digest(text))
}
pub fn base(api: &Api) -> PathBuf {
    #[cfg(feature = "smoke")]
    let dir = PathBuf::from(std::env::var_os("SIDEB_DATA").unwrap()).join("desktop-test");
    #[cfg(not(feature = "smoke"))]
    let dir = PathBuf::from(std::env::var_os("HOME").expect("macOS home"))
        .join("Library/Application Support/SideB/Offline");
    if api.local {
        dir.join("local")
    } else {
        dir.join(key(api.root.as_str()))
    }
}
// Immutable files keep the same event ID across retries and interrupted app sessions.
pub fn record(base: &Path, event: &serde_json::Value) -> std::io::Result<()> {
    let dir = base.join("events");
    fs::create_dir_all(&dir)?;
    let file = tempfile::NamedTempFile::new_in(&dir)?;
    serde_json::to_writer(file.as_file(), event)?;
    file.persist_noclobber(dir.join(format!("{}.json", uuid::Uuid::new_v4())))?;
    Ok(())
}

pub fn flush_events(api: &Api) {
    static SENDING: std::sync::Mutex<()> = std::sync::Mutex::new(());
    let Ok(_guard) = SENDING.try_lock() else {
        return;
    };
    drain(&base(api), |events| {
        api.post("listener", &events)
            .is_ok_and(|r| r.status().is_success())
    });
}

fn drain(base: &Path, mut send: impl FnMut(serde_json::Value) -> bool) {
    let Ok(files) = fs::read_dir(base.join("events")) else {
        return;
    };
    let mut pending = files.flatten().filter_map(|file| {
        let path = file.path();
        if path.extension()? != "json" || !file.file_type().ok()?.is_file() {
            return None;
        }
        let event = serde_json::from_slice(&fs::read(&path).ok()?).ok()?;
        Some((path, event))
    });
    loop {
        let (files, events): (Vec<_>, Vec<_>) = pending.by_ref().take(50).unzip();
        if files.is_empty() || !send(serde_json::Value::Array(events)) {
            break;
        }
        for file in files {
            if let Err(e) = fs::remove_file(file) {
                eprintln!("SideB: failed to acknowledge listening event: {e}");
            }
        }
    }
}

#[test]
fn retry_preserves_event_identity_until_accepted() {
    let tmp = tempfile::tempdir().unwrap();
    let event = serde_json::json!({"id":"one","kind":"heard","track":"a"});
    record(tmp.path(), &event).unwrap();
    let mut attempts = Vec::new();
    for ok in [false, true, true] {
        drain(tmp.path(), |body| {
            attempts.push(body);
            ok
        });
    }
    assert_eq!(
        attempts,
        [serde_json::json!([event]), serde_json::json!([event])]
    );
}

pub fn scan(api: &Api) -> Vec<(Track, PathBuf)> {
    let Ok(entries) = fs::read_dir(base(api)) else {
        return vec![];
    };
    entries
        .flatten()
        .filter_map(|entry| {
            if entry.file_name().len() != 64 || !entry.file_type().ok()?.is_dir() {
                return None;
            }
            let path = entry.path();
            let track: Track =
                serde_json::from_slice(&fs::read(path.join("track.json")).ok()?).ok()?;
            let file = path.join("track.opus");
            (entry.file_name() == std::ffi::OsStr::new(&key(&track.id))
                && file.metadata().ok()?.len() > 0)
                .then_some((track, file))
        })
        .collect()
}
unsafe extern "C" {
    fn sb_validate(file: *const c_char) -> bool;
}
fn download(api: Api, t: Track, auto: bool, rate: usize) -> Option<PathBuf> {
    let root = base(&api);
    fs::create_dir_all(&root).ok()?;
    let dest = root.join(key(&t.id));
    let staging = tempfile::tempdir_in(&root).ok()?;
    let path = staging.path().join("track.opus");
    let mut url = api.root.clone();
    url.path_segments_mut()
        .ok()?
        .pop_if_empty()
        .extend(["tracks", &t.id, &format!("opus{rate}")]);
    let mut response = api
        .client
        .get(url)
        .header("Cookie", format!("sideb={}", api.token))
        .timeout(Duration::from_secs(600))
        .send()
        .ok()?;
    if response.status() != 200 {
        return None;
    }
    let mut file = fs::File::create(&path).ok()?;
    let expected = response.content_length();
    let length = response.copy_to(&mut file).ok()?;
    if expected.is_some_and(|n| n != length) {
        return None;
    }
    file.sync_all().ok()?;
    drop(file);
    let name = CString::new(path.as_os_str().as_encoded_bytes()).ok()?;
    if !unsafe { sb_validate(name.as_ptr()) } {
        return None;
    }
    fs::write(
        staging.path().join("track.json"),
        serde_json::to_vec(&t).ok()?,
    )
    .ok()?;
    if t.cover == Some(true)
        && let Some(data) = api.art(&t.id, 1000)
    {
        let _ = fs::write(staging.path().join("cover"), data);
    }
    if let Some(level) = api.gain(&t.id)
        && let Ok(bytes) = serde_json::to_vec(&level)
    {
        let _ = fs::write(staging.path().join("gain"), bytes);
    }
    let wave = api.wave(&t.id);
    if !wave.is_empty() {
        let _ = fs::write(staging.path().join("wave"), wave);
    }
    if auto {
        fs::write(path.with_extension("cache"), []).ok()?
    }
    fs::rename(staging.path(), &dest).ok()?;
    Some(dest.join("track.opus"))
}
pub fn resource(file: &Path, name: &str) -> Option<Vec<u8>> {
    fs::read(file.parent()?.join(name)).ok()
}
impl Desktop {
    pub fn pin(&mut self, i: usize, cx: &mut Context<Self>) {
        let Some(s) = self.session.as_mut() else {
            return;
        };
        let id = &s.tracks[i].id;
        if s.cached.contains(id)
            && let Some(file) = s.files.get(id)
        {
            if fs::remove_file(file.with_extension("cache")).is_ok() {
                s.cached.remove(id);
            } else {
                self.message = "Не удалось закрепить трек"
            }
            cx.notify()
        }
    }
    pub fn download(&mut self, i: usize, cx: &mut Context<Self>) {
        if let Some(t) = self.session.as_ref().and_then(|s| s.tracks.get(i))
            && let Some(version) = &t.mesh_version
        {
            let body = serde_json::json!({"id":t.id,"version":version,"target":160,"original":false,"upgrade":false,"economy":false});
            let api = self.session.as_ref().unwrap().api.clone();
            let epoch = self.epoch;
            let task = cx.background_spawn(async move {
                api.post("siftmesh/saved", &body)
                    .is_ok_and(|r| r.status().is_success())
            });
            cx.spawn(async move |view, cx| {
                let ok = task.await;
                _ = view.update(cx, |v, cx| {
                    if v.epoch == epoch {
                        v.message = if ok {
                            "Добавлено в загрузки SiftMesh"
                        } else {
                            "Не удалось сохранить запись SiftMesh"
                        };
                        cx.notify()
                    }
                });
            })
            .detach();
            return;
        }
        if self.lib.downloading.contains(&i) {
            self.lib.pin_pending.insert(i);
            return;
        }
        self.fetch_file(i, false, cx)
    }
    pub fn fetch_file(&mut self, i: usize, auto: bool, cx: &mut Context<Self>) {
        let Some(s) = self.session.as_ref() else {
            return;
        };
        let track = s.tracks[i].clone();
        if s.files.contains_key(&track.id) || !self.lib.downloading.insert(i) {
            return;
        }
        let api = s.api.clone();
        let epoch = self.epoch;
        let rate = if auto {
            match self.sound.stream {
                0 => 160,
                n => n,
            }
        } else {
            self.sound.download
        };
        let job = cx.background_spawn(async move { download(api, track, auto, rate) });
        cx.spawn(async move |view, cx| {
            let result = job.await;
            _ = view.update(cx, |v, cx| {
                if v.epoch != epoch {
                    return;
                }
                v.lib.downloading.remove(&i);
                let pin = v.lib.pin_pending.remove(&i);
                let s = v.session.as_mut().unwrap();
                if let Some(path) = result {
                    if auto {
                        s.cached.insert(s.tracks[i].id.clone());
                    }
                    s.files.insert(s.tracks[i].id.clone(), path);
                    if pin && auto {
                        v.pin(i, cx)
                    }
                    if auto {
                        v.trim_cache(v.sound.limit as u64 * 1024 * 1024)
                    }
                    v.filter(cx)
                } else {
                    if !auto || pin {
                        v.lib.failed += 1;
                        v.message = "Не удалось скачать трек";
                    }
                    cx.notify()
                }
                v.pump_downloads(cx);
            });
        })
        .detach();
        cx.notify()
    }
    pub fn remove_download(&mut self, i: usize, cx: &mut Context<Self>) {
        let Some(s) = self.session.as_mut() else {
            return;
        };
        let id = &s.tracks[i].id;
        if self.current == Some(i) {
            self.message = "Сначала переключите трек";
            cx.notify();
            return;
        }
        if let Some(path) = s.files.get(id)
            && let Some(folder) = path.parent()
            && folder == base(&s.api).join(key(id))
        {
            if fs::remove_dir_all(folder).is_err() {
                self.message = "Не удалось удалить загрузку";
                cx.notify();
                return;
            }
            s.files.remove(id);
            s.cached.remove(id);
            self.filter(cx);
        }
    }
}

#[cfg(feature = "smoke")]
pub fn seed_test_login(address: String) {
    let root = Url::parse(&address).unwrap().join("/api/").unwrap();
    *TEST_LOGIN.lock().unwrap() = Some((root.to_string(), "offline-test".into()))
}

impl Desktop {
    pub fn download_all(&mut self, tracks: Vec<usize>, cx: &mut Context<Self>) {
        if self.lib.batch.is_empty() {
            self.lib.failed = 0;
            self.message = ""
        }
        let mut queued: std::collections::HashSet<_> = self.lib.batch.iter().copied().collect();
        for i in tracks {
            let Some(s) = self.session.as_ref() else {
                return;
            };
            let id = &s.tracks[i].id;
            if s.tracks[i].mesh_version.is_some() {
                continue;
            }
            if s.cached.contains(id) {
                self.pin(i, cx)
            } else if self.lib.downloading.contains(&i) {
                self.lib.pin_pending.insert(i);
            } else if !s.files.contains_key(id) && queued.insert(i) {
                self.lib.batch.push_back(i)
            }
        }
        self.pump_downloads(cx);
        cx.notify()
    }
    fn pump_downloads(&mut self, cx: &mut Context<Self>) {
        while self.lib.downloading.len() < 2 {
            let Some(i) = self.lib.batch.pop_front() else {
                break;
            };
            self.download(i, cx)
        }
    }
    pub fn cache_bytes(&self) -> u64 {
        let Some(s) = &self.session else { return 0 };
        s.cached
            .iter()
            .filter_map(|id| s.files.get(id)?.metadata().ok().map(|m| m.len()))
            .sum()
    }
    pub fn trim_cache(&mut self, limit: u64) {
        let mut used = self.cache_bytes();
        let upcoming = self
            .next_slot()
            .filter(|_| self.current.is_some() && self.status != 0)
            .map(|p| self.lib.queue[p]);
        let Some(s) = self.session.as_mut() else {
            return;
        };
        let mut files = s
            .cached
            .iter()
            .filter_map(|id| {
                let path = s.files.get(id)?;
                let info = path.metadata().ok()?;
                Some((info.modified().ok(), id.clone(), info.len()))
            })
            .collect::<Vec<_>>();
        files.sort();
        for (_, id, len) in files {
            if used <= limit {
                break;
            }
            if self.current.is_some_and(|i| s.tracks[i].id == id)
                || upcoming.is_some_and(|i| s.tracks[i].id == id)
            {
                continue;
            }
            if let Some(file) = s.files.get(&id)
                && file.with_extension("cache").is_file()
                && let Some(dir) = file.parent()
                && dir == base(&s.api).join(key(&id))
                && fs::remove_dir_all(dir).is_ok()
            {
                used = used.saturating_sub(len);
                s.cached.remove(&id);
                s.files.remove(&id);
            }
        }
    }
}
