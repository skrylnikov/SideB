use super::*;

static HTTP: LazyLock<Option<reqwest::Client>> = LazyLock::new(|| {
    reqwest::Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        .timeout(Duration::from_millis(200))
        .build()
        .ok()
});

fn swarms(track: &Value) -> impl Iterator<Item = &str> {
    track["variants"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|v| {
            let hash = v["hash"].as_str()?;
            valid_hash(hash).then(|| &hash[..40])
        })
}

pub(crate) async fn prefer(remote: &mut [Value], order: &mut [String]) {
    if remote.len() < 2 || std::env::var("SIDEB_TRACKER_AVAILABILITY").as_deref() != Ok("1") {
        return;
    }
    let Some(client) = HTTP.as_ref() else { return };
    let hashes: HashSet<_> = remote.iter().flat_map(swarms).collect();
    if !(2..=256).contains(&hashes.len()) {
        return;
    }
    let Ok(reply) = client
        .post("https://tracker.z-torrent.xyz/v1/availability")
        .json(&hashes)
        .send()
        .await
        .and_then(reqwest::Response::error_for_status)
    else {
        return;
    };
    let Ok(status) = reply.json::<Value>().await else {
        return;
    };
    rank(remote, order, &status);
}

fn rank(remote: &mut [Value], order: &mut [String], status: &Value) {
    // Preserve local slots and similarity within each group. DHT may still find other seeds.
    remote.sort_by_key(|t| !swarms(t).any(|h| status[h]["seeds"].as_u64().unwrap_or(0) > 0));
    let ids: HashSet<_> = remote.iter().filter_map(|t| t["id"].as_str()).collect();
    let mut ranked = remote.iter().filter_map(|t| t["id"].as_str());
    for id in order {
        if ids.contains(id.as_str())
            && let Some(next) = ranked.next()
        {
            next.clone_into(id);
        }
    }
}

#[test]
fn availability_preserves_local_slots_and_unknown_sources() {
    let track = |id: &str| json!({"id":id,"variants":[{"hash":id.repeat(64)}]});
    let mut remote = ["a", "b", "c", "d"].map(track);
    let mut order = ["a", "local", "b", "c", "d"].map(String::from);
    rank(
        &mut remote,
        &mut order,
        &json!({("c".repeat(40)):{"seeds":2},("d".repeat(40)):{"seeds":1},("a".repeat(40)):{"seeds":0}}),
    );
    assert_eq!(order, ["c", "local", "d", "a", "b"]);
    assert_eq!(remote[0]["id"], "c");
}
