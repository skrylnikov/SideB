// Run against the two local synthetic holders in SiftMesh/lab/community_media.py after sync().
use serde_json::json;
use siftmesh::mesh::guest_query;

#[tokio::main(flavor = "current_thread")]
async fn main() -> anyhow::Result<()> {
    let args: Vec<_> = std::env::args_os().skip(1).collect();
    assert!(
        args.len() == 2
            && args
                .iter()
                .all(|s| s.to_string_lossy().starts_with("/ip4/127.0.0.1/"))
    );
    let hits = guest_query(json!({"op":"search","text":"song"}), &args).await?;
    let hit = &hits["hits"][0];
    assert_eq!(hit["appearance"]["torrent"]["variants"][1]["index"], 8);
    let wave = guest_query(
        json!({"op":"wave","author":hit["author"],"id":hit["id"],"revision":hit["revision"]}),
        &args,
    )
    .await?;
    let sample = guest_query(json!({"op":"sample"}), &args).await?;
    for response in [wave, sample] {
        assert!(
            response["hits"]
                .as_array()
                .unwrap()
                .iter()
                .any(|x| x["id"] == hit["id"])
        );
    }
    println!("search, wave, sample passed");
    Ok(())
}
