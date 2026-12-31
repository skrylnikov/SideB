use super::*;
use std::fs;
use std::io::{BufRead, BufReader};
use std::path::PathBuf;
use std::process::{Child, Command, Stdio};

pub struct Core(Child);

impl Drop for Core {
    fn drop(&mut self) {
        drop(self.0.stdin.take());
        // The helper exits on EOF, including when the UI crashes.
        let _ = self.0.wait();
    }
}

fn home() -> PathBuf {
    #[cfg(feature = "smoke")]
    let path = PathBuf::from(std::env::var_os("SIDEB_DATA").unwrap()).join("desktop-test");
    #[cfg(not(feature = "smoke"))]
    let path =
        PathBuf::from(std::env::var_os("HOME").unwrap()).join("Library/Application Support/SideB");
    path.join("Local")
}

pub fn active() -> bool {
    home().join("active").is_file()
}
pub fn deactivate() -> bool {
    fs::remove_file(home().join("active")).is_ok()
}

fn launch(add: Vec<PathBuf>) -> std::io::Result<(Core, String, String)> {
    use std::os::unix::fs::DirBuilderExt;
    let dir = home();
    fs::DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(dir.join("work"))?;
    let config = dir.join("folders.json");
    let mut paths: Vec<PathBuf> = match fs::read(&config) {
        Ok(data) => serde_json::from_slice(&data)?,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Vec::new(),
        Err(e) => return Err(e),
    };
    let root = dir.canonicalize()?;
    for path in add {
        let path = path.canonicalize()?;
        if path.starts_with(&root) || root.starts_with(&path) || !path.is_dir() {
            return Err(std::io::Error::other("Выберите отдельную папку с музыкой"));
        }
        if !paths.contains(&path) {
            paths.push(path);
        }
    }
    let exe = std::env::current_exe()?;
    let bin = exe.parent().unwrap();
    let resources = bin.join("../Resources");
    let mut cmd = Command::new(bin.join("sideb-core"));
    let folders = serde_json::to_string(&paths)?;
    cmd.arg("--desktop")
        .current_dir(&resources)
        .env_clear()
        .env("PATH", format!("{}:/usr/bin:/bin", bin.display()))
        .env("HOME", &dir)
        .env("SIDEB_DATA", dir.join("data"))
        .env("SIDEB_WORK", dir.join("work"))
        .env("SIDEB_LIBRARIES", &folders)
        .env("SIDEB_ALBUM_SOURCE", "desktop")
        .env("SIDEB_SIFTMESH_BIN", bin.join("siftmesh-node"))
        .env("SIDEB_SIFTMESH_PEERS", include_str!("peers.txt"))
        .env("SIDEB_INDEX_PYTHON", resources.join("python/bin/python"))
        .env("PYTHONDONTWRITEBYTECODE", "1")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped());
    let mut core = Core(cmd.spawn()?);
    let mut line = String::new();
    BufReader::new(core.0.stdout.take().unwrap()).read_line(&mut line)?;
    let (url, token): (String, String) = serde_json::from_str(&line)?;
    let mut tmp = tempfile::NamedTempFile::new_in(&dir)?;
    std::io::Write::write_all(&mut tmp, folders.as_bytes())?;
    tmp.persist(config)?;
    Ok((core, url, token))
}

pub fn open(paths: Vec<PathBuf>) -> Result<Session, &'static str> {
    let (core, url, token) = launch(paths).map_err(|e| {
        eprintln!("SideB Local: {e}");
        "Не удалось открыть библиотеку. Проверьте папки и другие запущенные копии SideB"
    })?;
    let mut s = Session::local(&url, token)?;
    s.core = Some(core);
    fs::write(home().join("active"), b"").map_err(|_| "Не удалось сохранить режим")?;
    Ok(s)
}

impl Desktop {
    pub fn local(&mut self, choose: bool, cx: &mut Context<Self>) {
        if self.busy || self.session.is_some() {
            return;
        }
        self.busy = true;
        self.message = "Открываем библиотеку…";
        cx.notify();
        let prompt = choose.then(|| {
            cx.prompt_for_paths(PathPromptOptions {
                files: false,
                directories: true,
                multiple: true,
                prompt: Some("Добавить в SideB".into()),
            })
        });
        cx.spawn(async move |view, cx| {
            let paths = match prompt {
                Some(p) => p.await.ok().and_then(Result::ok).flatten(),
                None => Some(vec![]),
            };
            _ = view.update(cx, |v, cx| {
                if let Some(paths) = paths {
                    let task = cx.background_spawn(async move { open(paths) });
                    v.receive(task, cx)
                } else {
                    v.busy = false;
                    v.message = "";
                    cx.notify()
                }
            });
        })
        .detach()
    }
    pub fn await_scan(&mut self, cx: &mut Context<Self>) {
        let Some(s) = self.session.as_ref().filter(|s| s.api.local && s.scanning) else {
            return;
        };
        self.message = "Сканируем папки…";
        let epoch = self.epoch;
        let api = s.api.clone();
        let task = cx.background_spawn(async move {
            loop {
                std::thread::sleep(Duration::from_secs(1));
                let state = api
                    .get("desktop/scan")
                    .ok()?
                    .json::<serde_json::Value>()
                    .ok()?;
                if state != "running" {
                    return Some(());
                }
            }
        });
        cx.spawn(async move |view, cx| {
            let finished = task.await;
            _ = view.update(cx, |v, cx| {
                if epoch == v.epoch {
                    if finished.is_some()
                        && v.current.is_none()
                        && matches!(v.manager.page, None | Some(management::Page::Home))
                    {
                        v.refresh(cx)
                    } else {
                        v.message = "Обновите медиатеку";
                        cx.notify()
                    }
                }
            });
        })
        .detach()
    }
    pub fn refresh(&mut self, cx: &mut Context<Self>) {
        if self.busy {
            return;
        }
        let Some(s) = &self.session else { return };
        let api = s.api.clone();
        let epoch = self.epoch;
        self.busy = true;
        self.message = "Обновляем библиотеку…";
        let task = cx.background_spawn(async move { Session::fetch(api, false) });
        cx.spawn(async move |view, cx| {
            let result = task.await;
            _ = view.update(cx, |v, cx| {
                if epoch != v.epoch {
                    return;
                }
                v.busy = false;
                match result {
                    Ok(mut next) => {
                        let _ = v.save_queue_state();
                        let previous = v.session.as_mut().unwrap();
                        next.core = previous.core.take();
                        next.tracks.extend(
                            previous
                                .tracks
                                .iter()
                                .filter(|t| t.mesh_version.is_some())
                                .cloned(),
                        );
                        let playing = v.status == 2;
                        v.stop();
                        v.epoch += 1;
                        v.lib = Library::default();
                        v.message = next.warning;
                        if v.manager.page == Some(management::Page::Search) {
                            v.manager = Default::default();
                        }
                        v.session = Some(next);
                        v.await_scan(cx);
                        v.restore_queue(cx);
                        if playing && let Some(i) = v.current {
                            v.start_at(i, v.elapsed, cx)
                        }
                        v.filter(cx);
                        if v.manager.page == Some(management::Page::Home) {
                            v.open_page(management::Page::Home, cx);
                        }
                    }
                    Err(e) => v.message = e,
                }
                cx.notify()
            });
        })
        .detach()
    }
}
