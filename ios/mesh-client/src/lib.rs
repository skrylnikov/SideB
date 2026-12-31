pub use siftmesh::mesh::SearchReader;

pub async fn query(input: serde_json::Value) -> anyhow::Result<serde_json::Value> {
    // These are pinned catalog holders, distinct from the discovery-only seeds.
    if input["op"] == "torrent" {
        let holders = [
            "/ip4/135.106.198.172/tcp/4102/p2p/12D3KooWQPVXUr5F51KtZEZsuA79F8EmctaTtHL5YhgzBuuTrYPC".into(),
            "/ip4/150.241.64.177/tcp/4102/p2p/12D3KooWRP4vurutWuSgXTEAdjoKaqbpHXGBDmgYHtGJUW7zPEu2".into(),
        ];
        return siftmesh::mesh::guest_query(input, &holders).await;
    }
    siftmesh::mesh::guest_query(input, &[]).await
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[tokio::test]
    async fn malformed_requests_fail_before_discovery() {
        for request in [
            json!({"op":"publish"}),
            json!({"op":"torrent","hash":"invalid"}),
            json!({"op":"search","text":"  "}),
            json!({"op":"wave","author":"invalid","id":"abc","revision":1}),
        ] {
            assert!(query(request).await.is_err());
        }
    }
}
