//! Shared by queue lookahead, artwork and audio. No torrent is registered by a prefetch.
use super::*;
use base64::{Engine as _, engine::general_purpose::STANDARD};

const MAX_BYTES: usize = 512 << 10;
const ALBUMS: usize = 24;
type Entry = Arc<OnceCell<(Arc<[u8]>, Vec<Preview>)>>;

#[derive(Clone, Debug, Deserialize, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct Preview {
    indices: Vec<u8>,
    duration_ms: u32,
    energy: Option<f64>,
    levels: Vec<u8>,
}

// Only the signed SiftMesh envelope may provide display hints, never peer metadata.
fn previews(raw: &[u8]) -> Option<Vec<Preview>> {
    let field = raw.strip_prefix(b"d5:SideB")?;
    let split = field.iter().take(7).position(|v| *v == b':')?;
    let len = std::str::from_utf8(&field[..split])
        .ok()?
        .parse::<usize>()
        .ok()?;
    let tracks: Vec<Preview> =
        serde_json::from_slice(field.get(split + 1..split + 1 + len)?).ok()?;
    let mut seen = [false; 256];
    let valid = tracks.len() <= 256
        && tracks.iter().all(|t| {
            (1..=86_400_000).contains(&t.duration_ms)
                && t.levels.len() <= 384
                && t.energy.is_none_or(|v| (0.0..=1.0).contains(&v))
                && !t.indices.is_empty()
                && t.indices
                    .iter()
                    .all(|&i| !std::mem::replace(&mut seen[i as usize], true))
        });
    valid.then_some(tracks)
}

#[derive(Default)]
pub(super) struct Cache(Mutex<VecDeque<(String, Entry)>>);

pub(super) fn check_hash(hash: &str) -> Result<()> {
    ensure!(
        hash.len() == 64 && hash.bytes().all(|c| c.is_ascii_hexdigit()),
        "invalid album hash"
    );
    Ok(())
}

impl Cache {
    async fn entry(&self, hash: &str) -> Entry {
        let mut entries = self.0.lock().await;
        let item = entries
            .iter()
            .position(|(key, _)| key == hash)
            .and_then(|i| entries.remove(i))
            .unwrap_or_else(|| (hash.to_owned(), Entry::default()));
        let cell = item.1.clone();
        entries.push_front(item);
        entries.truncate(ALBUMS);
        cell
    }

    pub(super) async fn fetch(&self, hash: &str) -> Result<(Arc<[u8]>, Vec<Preview>)> {
        let cell = self.entry(hash).await;
        let load = cell.get_or_try_init(|| async {
            let reply = mesh_client::query(json!({"op":"torrent","hash":hash})).await?;
            let encoded = reply["metainfo"].as_str().context("missing torrent")?;
            ensure!(
                encoded.len() <= MAX_BYTES.div_ceil(3) * 4,
                "oversize metainfo"
            );
            let raw = STANDARD.decode(encoded)?;
            ensure!(raw.len() <= MAX_BYTES, "oversize metainfo");
            let clean = Client::verified_v2_metainfo(&discovery::magnet(hash, true), &raw)?;
            Ok::<_, anyhow::Error>((Arc::<[u8]>::from(clean), previews(&raw).unwrap_or_default()))
        });
        Ok(timeout(Duration::from_secs(8), load).await??.clone())
    }
}

impl Engine {
    pub(super) async fn open_mirror(
        &self,
        hash: &str,
        index: usize,
        mirror: &Mirror,
    ) -> Result<Torrent> {
        ensure!(
            mirror.public == self.public && mirror.metainfo.len() <= MAX_BYTES.div_ceil(3) * 4,
            "invalid mirror"
        );
        let raw = STANDARD.decode(&mirror.metainfo)?;
        // Strip every remote URL before adding the local, short-lived BEP 19 seed.
        let mut clean = Client::verified_v2_metainfo(&discovery::magnet(hash, self.public), &raw)?;
        let url = &mirror.url;
        ensure!(
            url.len() <= 4096 && url.ends_with('/'),
            "invalid mirror URL"
        );
        ensure!(clean.pop() == Some(b'e'), "invalid envelope");
        clean.extend_from_slice(format!("8:url-list{}:{url}e", url.len()).as_bytes());
        self.client
            .add_with(
                clean.as_slice(),
                AddOptions {
                    only_files: Some(vec![index]),
                    paused: true,
                    ..Default::default()
                },
            )
            .await
    }

    pub(super) async fn open_album(
        &self,
        hash: &str,
        index: usize,
        mut peers: Vec<SocketAddr>,
        interrupt: impl Future<Output = ()>,
    ) -> Result<Torrent> {
        let uri = discovery::magnet(hash, self.public);
        let mut options = AddOptions {
            only_files: Some(vec![index]),
            paused: true,
            ..Default::default()
        };
        // Race only metadata acquisition. Register exactly one paused transfer,
        // even when a mesh response and a peer arrive at the same time.
        let raw: Arc<[u8]> = tokio::select! {
            biased;
            _ = interrupt => bail!("Отменено"),
            Ok((raw, _)) = self.metadata.fetch(hash), if self.public => raw,
            Ok((raw, peer)) = self.client.resolve_metainfo(&uri, &peers) => {
                if let Some(addr) = peer && !peers.contains(&addr) {
                    peers.push(addr);
                }
                raw.into()
            },
            else => bail!("Не удалось получить метаданные раздачи"),
        };
        options.peers = peers;
        self.client.add_with(raw.as_ref(), options).await
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hints_are_bounded_and_unambiguous() {
        let wrap = |body: Value| {
            let text = body.to_string();
            format!("d5:SideB{}:{text}4:infodee", text.len())
        };
        let row = json!({"indices":[0,1],"durationMs":123456,"energy":0.2,"levels":[0,255]});
        assert_eq!(
            previews(wrap(json!([row])).as_bytes()).unwrap()[0].duration_ms,
            123456
        );
        assert!(previews(wrap(json!([row, row])).as_bytes()).is_none());
        assert!(previews(b"d5:SideB999999:[]e").is_none());
        assert!(previews(b"d4:infodee").is_none());
        let mut malformed = row;
        malformed["levels"] = json!(vec![1; 385]);
        assert!(previews(wrap(json!([malformed])).as_bytes()).is_none());
    }

    #[tokio::test]
    async fn only_verified_v2_metadata_with_local_trackers_enters_playback() -> Result<()> {
        let temp = tempfile::tempdir()?;
        let root = temp.path().canonicalize()?;
        let path = root.join("0000.opus");
        std::fs::write(&path, vec![7; 600_000])?;
        let owner = Client::builder()
            .download_dir(&root)
            .listen(([127, 0, 0, 1], 0).into())
            .trackers(false)
            .dht(false)
            .build()
            .await?;
        let source = owner
            .seed_with(
                path,
                Version::V2,
                vec!["https://invalid.invalid/announce".into()],
            )
            .await?;
        let hash = source
            .magnet()?
            .strip_prefix(MAGNET)
            .unwrap()
            .split('&')
            .next()
            .unwrap()
            .to_owned();
        let uri = discovery::magnet(&hash, true);
        let mut raw = source.metainfo()?;
        let clean = Client::verified_v2_metainfo(&uri, &raw)?;
        assert!(!clean.windows(7).any(|s| s == b"invalid"));
        assert!(
            Client::verified_v2_metainfo(&discovery::magnet(&"0".repeat(64), true), &raw).is_err()
        );
        let index = raw.len() - 3;
        raw[index] ^= 1;
        assert!(Client::verified_v2_metainfo(&uri, &raw).is_err());

        let mut engine = Engine::new(false, false).await?;
        engine.public = true;
        let cached: Arc<[u8]> = clean.into();
        engine
            .metadata
            .entry(&hash)
            .await
            .set((cached.clone(), vec![]))
            .unwrap();
        assert!(Arc::ptr_eq(&engine.metadata.fetch(&hash).await?.0, &cached));
        assert!(engine.client.torrents().is_empty());
        let torrent = timeout(
            Duration::from_secs(2),
            engine.open_album(&hash, 0, vec![owner.local_addr()], std::future::pending()),
        )
        .await??;
        assert_eq!(torrent.status()?.progress_bytes, 0);
        assert_eq!(torrent.info()?.trackers, discovery::trackers());
        assert_eq!(source.status()?.uploaded_bytes, 0);
        torrent.resume().await?;
        timeout(Duration::from_secs(6), torrent.wait()).await??;
        assert_eq!(torrent.read(0, 0, 600_000).await?, vec![7; 600_000]);
        Ok(())
    }

    #[tokio::test]
    async fn album_cache_is_bounded_and_shares_inflight_entries() {
        let cache = Cache::default();
        let first = cache.entry("first").await;
        assert!(Arc::ptr_eq(&first, &cache.entry("first").await));
        for n in 0..ALBUMS {
            cache.entry(&n.to_string()).await;
        }
        assert!(!Arc::ptr_eq(&first, &cache.entry("first").await));
    }
}
