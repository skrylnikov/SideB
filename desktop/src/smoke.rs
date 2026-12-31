use super::*;
unsafe extern "C" {
    fn sb_normalize(db: f64, peak: f64);
    fn sb_is_floating() -> bool;
    fn sb_gain() -> f32;
}
fn check_gain(value: f32) {
    assert!((unsafe { sb_gain() } - value).abs() < 0.001)
}
pub fn run(app: &mut Desktop, window: &mut Window, cx: &mut Context<Desktop>) {
    if let Some(path) = std::env::var_os("SIDEB_LOCAL_CHECK") {
        let job = cx.background_spawn(async move { local::open(vec![path.into()]) });
        app.receive(job, cx);
        let mut stage = 0;
        cx.spawn_in(window, async move |view, cx| {
            loop {
                cx.background_executor()
                    .timer(Duration::from_millis(300))
                    .await;
                view.update_in(cx, |v, win, cx| {
                    let Some(s) = &v.session else { return };
                    if s.scanning {
                        return;
                    }
                    assert!(s.api.local && !s.offline);
                    assert_eq!(s.tracks.len(), 1);
                    if v.current.is_none() {
                        eprintln!("Opening native overview");
                        v.show_page(management::Page::Operations, win, cx);
                        v.enqueue(0, cx);
                    } else if v.elapsed > 0.1 && stage < 9 {
                        use management::Page::*;
                        let (key, next) = [
                            ("operations", Jobs),
                            ("jobs", Shares),
                            ("siftmesh/albums", Metadata),
                            ("enrichment", Tracker),
                            ("settings/rutracker", History),
                            ("history?since=0", Search),
                            ("", General),
                            ("", Storage),
                            ("", Network),
                        ][stage];
                        if !key.is_empty() && v.manager.data[key].is_null() {
                            return;
                        }
                        eprintln!("Native section {stage} OK");
                        if next == General {
                            v.query.update(cx, |f, cx| f.set_value("Test", win, cx));
                            v.settings(win, cx);
                        } else {
                            v.show_page(next, win, cx);
                        }
                        assert!(v.manager.page == Some(next));
                        stage += 1;
                    } else if v.elapsed > 7.0 && stage == 9 {
                        let network = &v.manager.data["siftmesh/community"];
                        assert_eq!(network["receive"], false);
                        assert_eq!(network["mode"], "off");
                        v.close_page(win, cx);
                        assert!(v.manager.page == Some(management::Page::Search));
                        assert_eq!(v.query.read(cx).value().as_str(), "Test");
                        assert_eq!(v.lib.queue, [0]);
                        v.mesh_track(
                            serde_json::json!({
                                "id": format!("mesh-{}", "a".repeat(32)),
                                "meshVersion": format!("{}-0", "b".repeat(64)),
                                "artist": "Test", "album": "", "title": "Test", "duration": 45
                            }),
                            false,
                            cx,
                        );
                        assert_eq!(v.lib.queue, [0, 1]);
                        assert_eq!(v.current, Some(0));
                        assert!(
                            v.session
                                .as_ref()
                                .unwrap()
                                .stream(1)
                                .path()
                                .starts_with("/api/siftmesh/audio/mesh-")
                        );
                        let artist = v.session.as_ref().unwrap().tracks[1].credits()[0].0.clone();
                        v.navigate(Tab::Artists, Some(artist), win, cx);
                        assert_eq!(v.lib.heading, "Test");
                        assert_eq!(v.visible, [1]);
                        assert_eq!(v.lib.queue, [0, 1]);
                        v.remove(1, cx);
                        assert_eq!(unsafe { sb_rate() }, 0);
                        eprintln!("Stopping local core");
                        v.logout(win, cx);
                        println!("Local library, original playback and logout OK");
                        cx.quit()
                    }
                })
                .unwrap();
            }
        })
        .detach();
        return;
    }
    let url = std::env::var("SIDEB_TEST_URL").unwrap();
    assert!(url.starts_with("http://127.0.0.1:"));
    if std::env::var_os("SIDEB_OFFLINE_CHECK").is_some() {
        storage::seed_test_login(url);
        app.restore(cx);
        cx.spawn_in(window, async move |view, cx| {
            loop {
                cx.background_executor()
                    .timer(Duration::from_millis(300))
                    .await;
                view.update_in(cx, |v, win, cx| {
                    if let Some(session) = &v.session {
                        assert!(session.offline);
                        assert!(v.light);
                        assert_eq!(v.visible.len(), 1);
                        assert_eq!(v.lib.queue, vec![0, 0]);
                        assert_eq!(v.lib.cursor, 1);
                        if v.pending_start {
                            assert_eq!(v.status, 0);
                            assert_eq!(v.elapsed, 7.);
                            v.settings(win, cx);
                            v.show_page(management::Page::Playback, win, cx);
                            assert!(v.manager.page == Some(management::Page::Playback));
                            v.toggle_play(cx)
                        } else if v.elapsed > 7.3 {
                            v.close_page(win, cx);
                            assert_eq!(v.rate, 0);
                            check_gain(0.37);
                            v.stop();
                            v.remove_download(0, cx);
                            assert!(v.visible.is_empty());
                            println!(
                                "Cold offline start, playback and removal with server down OK"
                            );
                            cx.quit()
                        }
                    }
                })
                .unwrap()
            }
        })
        .detach();
        return;
    }
    app.address.update(cx, |s, cx| s.set_value(url, window, cx));
    app.password.update(cx, |s, cx| {
        s.set_value(std::env::var("SIDEB_PASSWORD").unwrap(), window, cx)
    });
    let handle = window.window_handle();
    cx.spawn_in(window, async move |view, cx| {
        let mut stage = 0;
        loop {
            cx.background_executor()
                .timer(Duration::from_millis(350))
                .await;
            // Occluded windows also need a frame to apply the mini-player resize.
            if matches!(stage, 6 | 7 | 101 | 13 | 22) {
                cx.update_window(handle, |_, win, cx| {
                    win.refresh();
                    win.draw(cx).clear(cx)
                })
                .unwrap();
            }
            view.update_in(cx, |app, win, cx| {
                advance(app, win, cx, &mut stage);
            })
            .unwrap()
        }
    })
    .detach();
}

fn advance(app: &mut Desktop, win: &mut Window, cx: &mut Context<Desktop>, stage: &mut usize) {
    if app.message == "Плейлист сохранён" {
        app.message = ""
    }
    assert!(app.message.is_empty(), "{}", app.message);
    match *stage {
        0 => app.login(win, cx),
        1 if app.session.is_some() => {
            let test = std::env::var("SIDEB_TEST_48").unwrap();
            assert!(test.starts_with("http://127.0.0.1:"));
            app.session.as_mut().unwrap().api.root = format!("{test}/api/").parse().unwrap();
            app.search.update(cx, |f, cx| f.set_value("Test", win, cx));
            app.search_everywhere(win, cx);
            *stage = 101;
            return;
        }
        101 if app.check_search() => {
            eprintln!("Combined library and SiftMesh search with leading artist OK");
            let root = std::env::var("SIDEB_TEST_URL").unwrap();
            app.session.as_mut().unwrap().api.root = format!("{}/api/", root.trim_end_matches('/'))
                .parse()
                .unwrap();
            app.close_page(win, cx);
            *stage = 1;
            assert_eq!(app.visible.len(), 3);
            app.search
                .update(cx, |s, cx| s.replace_all("FLAC", win, cx));
        }
        2 => {
            assert_eq!(app.visible.len(), 1);
            app.search.update(cx, |s, cx| s.replace_all("", win, cx));
        }
        3 => {
            assert_eq!(app.visible.len(), 3);
            app.lib.sort = library::Sort::Title;
            app.filter(cx);
            let session = app.session.as_ref().unwrap();
            assert!(
                app.visible
                    .windows(2)
                    .all(|pair| session.tracks[pair[0]].title <= session.tracks[pair[1]].title)
            );
            app.sound.stream = 64;
            app.sound.set_volume(37);
            app.sound.bands = [5, 3, 0, -1, 1];
            app.apply_sound(cx);
            app.navigate(Tab::Albums, None, win, cx);
            app.play_group(0, cx);
            app.like(0, cx);
            assert_eq!(app.lib.groups.len(), 1);
        }
        4 if app.elapsed > 0.3 && !app.lib.wave.is_empty() && app.lib.pending.is_empty() => {
            check_gain(0.37);
            app.sound.toggle_mute();
            check_gain(0.);
            app.sound.toggle_mute();
            check_gain(0.37);
            assert_eq!(app.rate, 64);
            unsafe { sb_normalize(-6.020599913, 1.) }
            check_gain(0.185);
            unsafe { sb_normalize(0., 1.) }
            app.sound.stream = 0;
            app.route();
            let key = app.lib.groups[0].key.clone();
            app.navigate(Tab::Albums, Some(key), win, cx);
            assert_eq!(app.visible.len(), 3);
            app.lib.as_list = true;
            app.navigate(Tab::Artists, None, win, cx);
            let artist = app.lib.groups[0].key.clone();
            app.navigate(Tab::Artists, Some(artist), win, cx);
            assert_eq!(app.lib.releases.len(), 1);
            assert_eq!(app.visible.len(), 3);
        }
        5 => {
            let album = app.lib.releases[0].key.clone();
            app.navigate(Tab::Albums, Some(album), win, cx);
            assert!(app.lib.parent_artist.is_some());
            app.back(win, cx);
            assert!(app.lib.tab == Tab::Artists && app.lib.detail.is_some());
            win.defer(cx, |win, cx| {
                win.dispatch_keystroke(Keystroke::parse("cmd-j").unwrap(), cx);
            });
        }
        // The resize event can arrive before render updates the native window level.
        6 if Desktop::compact(win.viewport_size()) && app.floating => {
            assert_eq!(app.current, Some(0));
            assert!(win.viewport_size().width <= px(365.));
            assert!(unsafe { sb_is_floating() });
            assert_eq!(app.status, 2);
            assert_eq!(app.lib.queue.len(), 3);
            check_gain(0.37);
            win.defer(cx, |win, cx| {
                win.dispatch_keystroke(Keystroke::parse("cmd-j").unwrap(), cx);
            });
        }
        7 if !Desktop::compact(win.viewport_size()) && !app.floating => {
            assert!(app.lib.tab == Tab::Artists && app.lib.detail.is_some());
            assert_eq!(app.current, Some(0));
            assert_eq!(app.lib.queue.len(), 3);
            assert!(!unsafe { sb_is_floating() });
            println!("Album grid, artist releases, back and floating mini-player round trip OK");
        }
        8 => {
            app.navigate(Tab::Liked, None, win, cx);
            assert_eq!(app.visible, vec![0]);
            unsafe { sb_toggle() }
        }
        9 if app.status == 0 => unsafe {
            app.sound.system_theme = false;
            app.sound.light = !app.light;
            app.apply_theme(win, cx);
            app.save_sound(cx);
            sb_seek(23.);
            sb_toggle()
        },
        10 if app.elapsed > 22. => {
            assert_eq!(app.visible, vec![0]);
        }
        11 if app.current == Some(1) && app.elapsed > 0.2 => {
            assert_eq!(app.lib.cursor, 1);
            check_gain(0.37);
            assert_eq!(app.lib.advances, 1);
            app.enqueue(0, cx);
            app.navigate(Tab::Queue, None, win, cx);
            assert_eq!(app.visible, vec![0, 1, 2, 0]);
            app.remove(0, cx);
            assert_eq!(app.lib.cursor, 0);
            assert_eq!(app.current, Some(1));
            app.play_next(2, cx);
            assert_eq!(app.visible, vec![1, 2, 2, 0]);
            app.move_slot(0, 3, cx);
            assert_eq!(app.lib.cursor, 3);
            app.move_slot(3, 0, cx);
            app.remove(1, cx);
            assert_eq!(app.visible, vec![1, 2, 0]);
            app.list_name
                .update(cx, |s, cx| s.set_value("Тест", win, cx));
            app.save_queue(win, cx);
        }
        12 if app.lib.tab == Tab::Lists && app.lib.detail.is_some() => {
            let list = &app.session.as_ref().unwrap().playlists[0];
            let id = list.id;
            let edit = match list.version {
                1 => Some(actions::Edit::Rename("Тест 2".into())),
                2 => Some(actions::Edit::Add(0)),
                3 => Some(actions::Edit::Move(3, 0)),
                4 => Some(actions::Edit::Remove(0)),
                _ => None,
            };
            if let Some(edit) = edit {
                if !app.lib.saving {
                    app.edit(id, edit, win, cx)
                }
                return;
            }
            assert_eq!(app.visible, vec![1, 2, 0]);
            app.navigate(Tab::Artists, None, win, cx);
            assert_eq!(app.lib.groups.len(), 1);
            app.navigate(Tab::Lists, None, win, cx);
            let album_art = app
                .session
                .as_ref()
                .unwrap()
                .tracks
                .iter()
                .position(|t| t.cover == Some(true))
                .unwrap();
            app.play(album_art, cx);
            app.show_page(management::Page::Player, win, cx);
        }
        13 if app
            .spin
            .read(cx)
            .samples
            .first()
            .is_some_and(|start| start.elapsed() >= Duration::from_secs(3)) =>
        {
            let cover = app.lib.cover.as_ref().expect("missing embedded cover");
            let decoded = ::image::load_from_memory(&cover.bytes).unwrap();
            assert_eq!((decoded.width(), decoded.height()), (320, 320));
            let samples = &app.spin.read(cx).samples;
            let samples = &samples[samples
                .partition_point(|t| t.duration_since(samples[0]) < Duration::from_millis(500))..];
            assert!(samples.len() > 1);
            let mut intervals = samples
                .windows(2)
                .map(|pair| pair[1].duration_since(pair[0]))
                .collect::<Vec<_>>();
            intervals.sort_unstable();
            println!(
                "Vinyl frame intervals after warmup: median {:?}, p95 {:?}",
                intervals[intervals.len() / 2],
                intervals[intervals.len() * 95 / 100]
            );
            let duration = samples
                .last()
                .unwrap()
                .duration_since(samples[0])
                .as_secs_f64();
            println!(
                "Vinyl with cover: {} renders in {:.3}s ({:.1}/s)",
                samples.len(),
                duration,
                (samples.len() - 1) as f64 / duration
            );
            let before = app.elapsed;
            app.drag = Some(deck::Drag::seek(
                px(145.),
                Bounds::new(point(px(0.), px(0.)), size(px(290.), px(42.))),
            ));
            app.update_drag(px(165.), true, cx);
            assert!(app.shortcut(&Keystroke::parse("escape").unwrap(), win, cx));
            assert!(app.drag.is_none());
            assert_eq!(app.elapsed, before);
            println!("Fine seek cancellation OK");
            assert!(app.shortcut(&Keystroke::parse("cmd-f").unwrap(), win, cx));
            assert!(!app.shortcut(&Keystroke::parse("space").unwrap(), win, cx));
            assert!(app.shortcut(&Keystroke::parse("escape").unwrap(), win, cx));
            assert!(app.shortcut(&Keystroke::parse("up").unwrap(), win, cx));
            check_gain(0.42);
            assert!(app.shortcut(&Keystroke::parse("down").unwrap(), win, cx));
            check_gain(0.37);
            println!("Rotating cover, keyboard controls and input focus OK");
            app.logout(win, cx);
            app.password.update(cx, |field, cx| {
                field.set_value(std::env::var("SIDEB_PASSWORD").unwrap(), win, cx)
            });
            app.login(win, cx);
        }
        14 if app.session.is_some() => {
            app.navigate(Tab::Liked, None, win, cx);
            assert_eq!(app.visible, vec![0]);
            app.navigate(Tab::Lists, None, win, cx);
            assert_eq!(app.lib.groups[0].tracks, vec![1, 2, 0]);
            assert_eq!(app.lib.groups[0].title, "Тест 2");
            app.sound.download = 48;
            app.download_all(vec![0, 2, 0], cx);
        }
        15 if app.lib.downloading.is_empty() => {
            assert_eq!(app.session.as_ref().unwrap().files.len(), 2);
            app.trim_cache(0);
            assert_eq!(app.session.as_ref().unwrap().files.len(), 2);
            app.remove_download(2, cx);
            println!("Fixed Opus, ReplayGain, queue moves, playlist edits and batch downloads OK");
            app.navigate(Tab::Downloads, None, win, cx);
            assert_eq!(app.visible, vec![0]);
            app.lib.queue = vec![2, 0, 0];
            app.lib.cursor = 2;
            app.current = Some(0);
            app.elapsed = 4.;
            app.save_queue_state().unwrap();
            app.stop();
            app.lib.queue.clear();
            app.session = None;
            app.restore(cx);
        }
        16 if app.session.is_some() => {
            app.navigate(Tab::Downloads, None, win, cx);
            assert_eq!(app.visible, vec![0]);
            assert_eq!(app.lib.queue, vec![2, 0, 0]);
            assert_eq!(app.lib.cursor, 2);
            assert!(app.pending_start);
            assert_eq!(app.elapsed, 4.);
            assert!(app.shortcut(&Keystroke::parse("space").unwrap(), win, cx));
        }
        17 if app.elapsed > 4.3 => {
            assert_eq!(app.rate, 0);
            app.radio(0, false, cx);
        }
        18 if !app.lib.mixing => {
            assert_eq!(app.lib.radio, Some(0));
            let pick = &app.lib.picks[&app.current.unwrap()];
            assert!(!pick.reason.is_empty());
            assert_eq!(pick.context[6], 1.);
            assert_eq!(app.lib.queue.len(), 3);
            let count = app.session.as_ref().unwrap().profile.model.count;
            for _ in 0..2 {
                app.lib.listened = 1.;
                app.step(1, cx);
            }
            assert_eq!(app.session.as_ref().unwrap().profile.model.count, count);
            assert_eq!(app.lib.skipped.len(), 2);
            *stage = 100;
            return;
        }
        100 if !app.lib.mixing => {
            assert_eq!(app.lib.cursor, 2);
            let current = app.current.unwrap();
            assert_eq!(app.lib.picks[&current].reason, "Смена направления");
            let manual = (current + 1) % 3;
            app.play_next(manual, cx);
            app.lib.previous_quick_skip = true;
            app.lib.listened = 1.;
            app.step(1, cx);
            assert_eq!(app.current, Some(manual));
            eprintln!("Two quick skips and manual queue priority OK");
            app.end_radio();
            assert!(app.lib.skipped.is_empty());
            *stage = 18;
            app.stop();

            app.navigate(Tab::Tracks, None, win, cx);
            assert_eq!(
                app.visible,
                [0, 1, 2],
                "unnumbered tracks keep their album order"
            );
            app.sound.auto = true;
            app.sound.transition = 2;
            app.apply_sound(cx);
            app.choose(0, cx);
            win.defer(cx, |w, cx| {
                w.dispatch_keystroke(Keystroke::parse("cmd-,").unwrap(), cx);
            });
        }
        19 if app.session.as_ref().unwrap().cached.len() == 1 => {
            assert!(app.manager.page == Some(management::Page::General));
            app.show_page(management::Page::Playback, win, cx);
            let s = app.session.as_ref().unwrap();
            assert!(s.cached.contains(&s.tracks[1].id));
            app.pin(1, cx);
            assert!(app.session.as_ref().unwrap().cached.is_empty());
            app.sound.auto = false;
            app.apply_sound(cx);
            assert_eq!(sound::Sound::load().bands, [5, 3, 0, -1, 1]);
            assert_eq!(sound::Sound::load().transition, 2);
            app.lib.advances = 0;
            unsafe { sb_seek(18.) }
        }
        20 if app.elapsed > 18. => {
            assert!(app.manager.page == Some(management::Page::Playback));
            app.show_page(management::Page::Storage, win, cx);
            assert!(app.shortcut(&Keystroke::parse("escape").unwrap(), win, cx));
            assert!(app.manager.page.is_none() && app.lib.tab == Tab::Tracks);
            println!("Settings shortcut, playback, storage and return OK");
        }
        21 if app.current == Some(0) => {
            assert!(app.elapsed < 23., "crossfade did not start");
            return;
        }
        21 if app.current == Some(1) => {
            assert_eq!(app.rate, 0);
            assert!(app.elapsed < 1.);
            check_gain(0.37);
            assert_eq!(app.lib.advances, 1);
            assert_eq!(app.lib.cursor, 1);
            app.stop();
            app.remove_download(1, cx);
            println!("Cache, pin, EQ settings and transition OK");
            let test = std::env::var("SIDEB_TEST_48").unwrap();
            assert!(test.starts_with("http://127.0.0.1:"));
            app.session.as_mut().unwrap().api.root = format!("{test}/api/").parse().unwrap();
            app.open_page(management::Page::Search, cx);
            let offer = |id: &str, artist: &str, album: &str| {
                serde_json::json!({
                    "id": format!("mesh-{}", id.repeat(32)), "meshVersion": format!("{}-0", "b".repeat(64)),
                    "cover":true, "artworkHash":if album=="Silence" {"1".repeat(64)} else {"2".repeat(64)},
                    "artist": artist, "album": album, "title": id, "duration": 0
                })
            };
            let track = offer("a", "Test", "Silence");
            app.manager.result = serde_json::json!({"hits":[
                {"playable":track}, {"playable":offer("b", "TEST", "Silence")},
                {"playable":offer("c", "Test", "Second")}, {"playable":offer("d", "Other", "Silence")},
                {"playable":offer("x", "Test", "Invalid")}
            ]});
            app.mesh_track(track, true, cx);
            let t = &app.session.as_ref().unwrap().tracks[app.current.unwrap()];
            let artist = t.credits()[0].0.clone();
            app.navigate(Tab::Artists, Some(artist), win, cx);
            assert_eq!(app.lib.heading, "Test");
            assert_eq!(app.visible, [0, 1, 2, 3, 4, 5]);
            assert_eq!(app.lib.releases.len(), 2);
        }
        22 if !app.lib.catalog_status.starts_with("Ищем") && app.lib.loading.is_empty() => {
            assert_eq!(app.visible, [0, 1, 2, 3, 4, 5, 6]);
            assert!(app.lib.cover.is_some(), "missing SiftMesh cover in player");
            let tracks = &app.session.as_ref().unwrap().tracks;
            assert_eq!(tracks[3].cover_key(), tracks[4].cover_key());
            assert!(app.lib.thumbs[tracks[4].cover_key()].is_some());
            assert!(
                app.lib.thumbs[tracks[5].cover_key()].is_some(),
                "missing second release artwork"
            );
            let session = app.session.as_mut().unwrap();
            let album = session.tracks[app.current.unwrap()].album_key();
            app.navigate(Tab::Albums, Some(album), win, cx);
            let root = std::env::var("SIDEB_TEST_URL").unwrap();
            app.session.as_mut().unwrap().api.root = format!("{}/api/", root.trim_end_matches('/'))
                .parse()
                .unwrap();
            assert_eq!(app.visible, [0, 1, 2, 3, 4, 6]);
            assert_eq!(app.lib.heading, "Silence");
        }
        23 if app.elapsed > 0.3 && !app.lib.catalog_status.starts_with("Ищем") => {
            assert_eq!(app.visible, [0, 1, 2, 3, 4, 6, 8]);
            assert_eq!(app.current, Some(3));
            assert_eq!(app.lib.queue, [3]);
            app.back(win, cx);
            assert_eq!(app.visible, [0, 1, 2, 3, 4, 5, 6, 8]);
            app.back(win, cx);
            assert_eq!(app.lib.groups.len(), 1);
            assert_eq!(app.lib.groups[0].tracks.len(), 3);
            eprintln!("SiftMesh playback, artist, album and merged local library OK");
            check_gain(0.37);
            assert_eq!(app.rate, 48);
            println!(
                "Downloads, session restore, offline Opus, radio, GPUI login, search, Opus, seek, queue, theme, albums, artists, cover, waveform and persisted likes/playlists OK"
            );
            app.stop();
            app.lib.queue = vec![0, 1, 0];
            app.lib.cursor = 2;
            app.current = Some(0);
            app.pending_start = true;
            app.elapsed = 7.;
            cx.quit()
        }
        _ => return,
    }
    *stage += 1;
    eprintln!("Desktop smoke step {}", *stage);
}
