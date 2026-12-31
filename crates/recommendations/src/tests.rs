use super::*;
use serde_json::json;

fn wave() -> Request {
    serde_json::from_value(json!({
        "tracks":[
            {"id":"a","recording":"rec","artist":"Alpha","energy":0.1},
            {"id":"copy","recording":"rec","artist":"Alpha","energy":0.1},
            {"id":"b","artist":"Alpha","energy":0.2},
            {"id":"c","artist":"Beta","energy":0.8},
            {"id":"d","artist":"Gamma","energy":0.6}
        ],"now":10*DAY,"limit":5,"seed":32,
        "profile":{"taste":{"rec":{"liked":true,"lastHeard":DAY}}}
    }))
    .unwrap()
}
#[test]
fn discovery_distinguishes_recordings_from_artists() {
    let mut q = wave();
    q.recent.push(q.tracks[0].clone());
    q.discovery = Some(0);
    let picks = q.rank();
    assert_eq!(picks.len(), 3);
    assert_eq!(picks[0].index, 2);
    assert_eq!(picks[0].context[5], 1.);
    q.discovery = Some(100);
    assert!(q.rank()[0].index >= 3);
    q.mode = 4;
    assert!(q.rank().is_empty());
    q.recent.clear();
    assert_eq!(q.rank()[0].index, 0);
}
#[test]
fn filters_are_hard_even_for_network_and_station() {
    let mut q = wave();
    q.anchor = Some(q.tracks[1].clone());
    q.start_station = true;
    q.profile.taste.get_mut("rec").unwrap().hidden = true;
    q.profile.taste.entry("c".into()).or_default().snoozed_until = Some(q.now + 1);
    q.failed.insert("d".into());
    q.mesh_order = vec!["d".into(), "c".into()];
    assert_eq!(q.rank().iter().map(|p| p.index).collect::<Vec<_>>(), [2]);
    q.now += 1;
    assert_eq!(q.rank().len(), 2);
}
#[test]
fn sound_and_feedback_are_reproducible() {
    let mut q = wave();
    q.recent.push(q.tracks[0].clone());
    q.mesh_order = vec!["d".into()];
    q.sound = Some(
        serde_json::from_value(json!({"ids":["a","c"],"rankings":{"DSP":[[1,-1,88,1]]}})).unwrap(),
    );
    let first = q.rank();
    assert_eq!(first[0].index, 4);
    assert_eq!(first[0].context[0], 1.);
    assert_eq!(
        serde_json::to_string(&first).unwrap(),
        serde_json::to_string(&q.rank()).unwrap()
    );
    let other = first.iter().find(|p| p.index == 3).unwrap();
    assert_eq!(other.context[1], 1.);
    assert_eq!(reward("skip", None), None);
    assert_eq!(reward("next", None), None);
    assert_eq!(reward("error", None), None);
    for _ in 0..5 {
        q.profile
            .model
            .observe(first[0].context, reward("hide", Some(true)).unwrap());
        q.profile
            .model
            .observe(other.context, reward("like", Some(true)).unwrap());
    }
    assert_eq!(q.rank()[0].index, 3);
}
#[test]
fn skipped_recording_stops_steering_only_this_session() {
    let mut q = wave();
    q.recent = vec![q.tracks[3].clone(), q.tracks[1].clone()];
    q.mesh_order = vec!["b".into()];
    q.sound = Some(
        serde_json::from_value(json!({
            "ids":["c","d"], "rankings":{"DSP":[[1]]}
        }))
        .unwrap(),
    );
    let before = q.rank();
    assert_eq!(before[0].index, 2);
    q.skipped.insert("rec".into());
    let picks = q.rank();
    let b = &picks.iter().find(|p| p.index == 2).unwrap().context;
    assert_eq!((b[0], b[3], b[4]), (0., 0., 0.));
    assert_eq!(picks.iter().find(|p| p.index == 4).unwrap().context[1], 1.);
    q.skipped.clear();
    assert_eq!(q.rank()[0].context, before[0].context);
}
#[test]
fn no_data_and_bad_mode() {
    let mut q = wave();
    q.mode = 999;
    assert!(q.rank().is_empty());
    q.mode = 0;
    q.tracks.clear();
    assert!(q.rank().is_empty());
}

#[test]
fn two_directions_and_a_switch_with_equal_energy() {
    let mut q: Request = serde_json::from_value(json!({
        "tracks":[{"id":"one"},{"id":"two"},{"id":"near"},{"id":"other"},{"id":"neutral"}],
        "profile":{"taste":{"one":{"liked":true},"two":{"plays":3}}},
        "recent":[{"id":"s1"},{"id":"s2"}],
        "sound":{"ids":["one","two","s1","s2","near","other"],
            "rankings":{"CLAP Music":[[2,3,4],[5],[4],[4]]}},
        "excluded":["one","two"],"limit":1
    }))
    .unwrap();
    for seed in 0..50 {
        q.seed = seed;
        q.change = false;
        assert_eq!(q.rank()[0].index, 2);
        q.change = true;
        assert_eq!(q.rank()[0].index, 3);
    }
    q.profile.taste.get_mut("two").unwrap().hidden = true;
    q.failed.insert("other".into());
    assert_eq!(q.rank()[0].index, 4);
}

#[test]
fn change_uses_played_tracks_only() {
    let mut q = wave();
    q.recent = vec![
        q.tracks[0].clone(),
        q.tracks[2].clone(),
        q.tracks[3].clone(),
    ];
    q.current = Some("b".into());
    q.change = true;
    assert_eq!(q.rank()[0].index, 4);
    q.limit = 0;
    assert!(q.rank().is_empty());
}

#[test]
fn album_preference_is_independent_of_edition() {
    for (fields, key) in [
        (
            json!({"albumKey":r#"["Album","Band"]"#,"groupArtist":"Band"}),
            r#"["Band","Album"]"#,
        ),
        (json!({"albumKey":"release:mb","release":"mb"}), "mb"),
        (
            json!({"albumKey":"release:mb","release":"mb","originalAlbum":"prior"}),
            "prior",
        ),
        (json!({"albumArtist":"Band"}), r#"["Band","Album"]"#),
    ] {
        let mut track = json!({"artist":"Guest","album":"Album","id":"a"});
        track
            .as_object_mut()
            .unwrap()
            .extend(fields.as_object().unwrap().clone());
        let q: Request = serde_json::from_value(json!({
            "tracks":[track],"limit":1,"profile":{"albums":[key]}
        }))
        .unwrap();
        assert_eq!(q.rank()[0].context[2], 1.);
    }
}
