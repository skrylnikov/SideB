// Shared by the HTTP range server and the iOS decoder.
use anyhow::{Result, ensure};
use tokio::sync::mpsc;
use ztorrent_rust::{Playback, Torrent, TorrentInfo};

pub struct Reader<'a> {
    torrent: &'a Torrent,
    file: usize,
    length: usize,
    pub block_size: usize,
    ready: Vec<bool>,
    next: usize,
    pending: Vec<usize>,
    playback: Option<(Playback, u32)>,
}

impl<'a> Reader<'a> {
    pub fn new(torrent: &'a Torrent, info: &TorrentInfo, file: usize, kbps: u32) -> Result<Self> {
        let length = info.files[file].length;
        let block_size = info.piece_size.min(64 << 10);
        let playback = if (6..=10000).contains(&kbps) {
            Some((torrent.playback(file)?, kbps * 125))
        } else {
            None
        };
        Ok(Self {
            torrent,
            file,
            length,
            block_size,
            playback,
            ready: vec![false; length.div_ceil(block_size)],
            next: 0,
            pending: Vec::new(),
        })
    }

    pub async fn next(
        &mut self,
        requests: &mut mpsc::Receiver<usize>,
    ) -> Result<Option<(usize, Vec<u8>)>> {
        while self.next < self.ready.len() {
            let size = self.block_size;
            let block = self.pending.last().copied().unwrap_or(self.next);
            let offset = block * size;
            let read = async {
                match &mut self.playback {
                    Some((player, rate)) if !self.pending.is_empty() => {
                        player.read(offset as u64, size, *rate).await
                    }
                    _ => self.torrent.read(self.file, offset as u64, size).await,
                }
            };
            // A new seek preempts a stalled read. Keep older HTTP ranges until served.
            let data = tokio::select! {
                biased;
                Some(position) = requests.recv(), if self.pending.len() < requests.max_capacity() => {
                    let block = position / size;
                    if self.ready.get(block) == Some(&false) && !self.pending.contains(&block) {
                        self.pending.push(block);
                    }
                    continue;
                }
                data = read => data?,
            };
            self.pending.pop();
            ensure!(data.len() == size.min(self.length - offset), "short read");
            self.ready[block] = true;
            while self.ready.get(self.next) == Some(&true) {
                self.next += 1;
            }
            return Ok(Some((offset, data)));
        }
        Ok(None)
    }
}
