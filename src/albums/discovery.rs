// Library sessions require exactly this same-host pair: HTTPS /announce and WSS /.
const TRACKERS: [&str; 2] = [
    "https://tracker.z-torrent.xyz/announce",
    "wss://tracker.z-torrent.xyz/",
];

pub fn configure(
    builder: ztorrent_rust::ClientBuilder,
    public: bool,
) -> ztorrent_rust::ClientBuilder {
    let builder = builder
        .dht(public)
        .utp(public)
        .trackers(public)
        .web_seeds(false);
    if public {
        builder
            .public_trackers_only()
            .prefer_tcp_encryption()
            .webrtc(vec!["stun:turn.z-torrent.xyz:3478".into()])
    } else {
        builder
    }
}

pub fn trackers() -> Vec<String> {
    TRACKERS.map(String::from).into()
}

pub fn trusted(urls: &[String]) -> bool {
    urls.iter().all(|url| TRACKERS.contains(&url.as_str()))
}

pub fn magnet(hash: &str, public: bool) -> String {
    let mut uri = format!("{}{hash}", super::MAGNET);
    if public {
        for tracker in trackers() {
            uri.push_str("&tr=");
            uri.push_str(&tracker);
        }
    }
    uri
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;
    use ztorrent_rust::{Client, Version};

    #[test]
    fn only_own_trackers() {
        let hash = "a".repeat(64);
        assert!(!magnet(&hash, false).contains("&tr="));
        assert!(trusted(&trackers()));
        assert!(!trusted(&["https://example.org/".into()]));
        for tracker in TRACKERS {
            assert!(magnet(&hash, true).contains(tracker));
        }
    }

    #[tokio::test]
    #[ignore = "announces synthetic data to the public Z-Torrent tracker"]
    async fn webtorrent_roundtrip() -> anyhow::Result<()> {
        let root = tempfile::tempdir()?;
        let dest = tempfile::tempdir()?;
        let data = format!("SideB test {:?}", std::time::SystemTime::now()).repeat(512);
        let path = root.path().canonicalize()?.join("test.bin");
        std::fs::write(&path, &data)?;
        let local = || {
            configure(Client::builder(), true)
                .dht(false)
                .utp(false)
                .peer_exchange(false)
        };
        let seed = local()
            .download_dir(root.path().canonicalize()?)
            .build()
            .await?;
        let reader = local()
            .download_only()
            .download_dir(dest.path())
            .build()
            .await?;
        let source = seed
            .seed_with(path, Version::V2, vec![TRACKERS[1].into()])
            .await?;
        tokio::time::sleep(Duration::from_secs(2)).await;
        let uri = source.magnet()?;
        let torrent =
            tokio::time::timeout(Duration::from_secs(18), reader.add(uri.as_str())).await??;
        assert!(trusted(&torrent.info()?.trackers));
        let bytes =
            tokio::time::timeout(Duration::from_secs(30), torrent.read(0, 0, data.len())).await??;
        assert_eq!(bytes, data.as_bytes());
        Ok(())
    }
}
