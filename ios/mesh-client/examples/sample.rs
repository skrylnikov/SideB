use std::collections::BTreeSet;
#[tokio::main(flavor = "current_thread")]
async fn main() -> anyhow::Result<()> {
    let reply = mesh_client::query(serde_json::json!({"op":"sample"})).await?;
    let hits = reply["hits"].as_array().unwrap();
    let mut names = BTreeSet::new();
    for h in hits {
        if h["appearance"]["torrent"]["variants"]
            .as_array()
            .unwrap()
            .iter()
            .any(|v| v["format"] == "opus" && v["bytes"].as_u64().unwrap_or(0) <= 48 << 20)
        {
            names.insert(h["card"]["artist"].as_str().unwrap());
        }
    }
    println!("{} hits, {} artists: {:?}", hits.len(), names.len(), names);
    Ok(())
}
