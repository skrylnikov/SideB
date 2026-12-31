use super::*;

#[cfg(test)]
pub(super) async fn publish(
    base: &Path,
    rows: &[Row],
    owner: &Client,
    options: Profiles,
    prior: Option<&str>,
) -> Result<Album> {
    publish_at(
        (base, &base.parent().unwrap().join("cache")),
        rows,
        owner,
        options,
        prior,
        None,
        None,
    )
    .await
}

pub(super) async fn publish_at(
    (base, cache): (&Path, &Path),
    rows: &[Row],
    owner: &Client,
    options: Profiles,
    prior: Option<&str>,
    db: Option<&sqlx::SqlitePool>,
    previous: Option<(Profiles, &[Vec<Variant>])>,
) -> Result<Album> {
    ensure!(
        options
            .compact
            .is_none_or(|k| matches!(k, 32 | 48 | 64 | 80 | 96)),
        "unsupported bitrate"
    );
    let raw = serde_json::to_string(&members(rows))?;
    let key = options.key(&raw);
    let old_folder = base
        .join("pins")
        .join(previous.map(|(p, _)| p).unwrap_or_default().key(&raw))
        .join("album");
    let path = base.join("pins").join(key);
    let restore = prior.is_some();
    let existing = path.try_exists()?;
    ensure!(!existing || restore, "unexpected previous seed directory");
    fs::create_dir_all(&path).await?;
    let dir = SeedDir {
        path,
        keep: existing,
    };

    let mut encoded = vec![];
    let mut manifest = Vec::new();
    let mut index = 0;
    let folder = dir.path.join("album");
    fs::create_dir_all(&folder).await?;
    ensure!(folder.canonicalize()? == folder, "invalid seed folder");
    for (n, (id, path, stamp, metadata)) in rows.iter().enumerate() {
        let path = Path::new(path);
        ensure!(
            path.is_absolute() && crate::cue::current(path, stamp),
            "changed or noncanonical track"
        );
        let ext = path
            .extension()
            .context("missing extension")?
            .to_string_lossy()
            .to_lowercase();
        ensure!(FORMATS.contains(&ext.as_str()), "unsupported extension");
        let meta = fs::metadata(crate::cue::source(path)).await?;
        ensure!(meta.is_file(), "changed track");
        let mut variants = vec![];
        let tags: Value = serde_json::from_str(metadata).unwrap_or_default();
        let mut parents: Vec<variants::Stage> =
            serde_json::from_value(tags["lineage"].clone()).unwrap_or_default();
        let source = if let Some(last) = parents.pop() {
            ensure!(last.format == ext, "unexpected source lineage");
            last
        } else {
            let rate = if ext == "flac" {
                0
            } else if restore && let Some(rate) = tags["bitrate"].as_u64() {
                (rate / 1000).min(10000) as u32
            } else {
                (catalog::inspect(path).await?["bitrate"]
                    .as_u64()
                    .unwrap_or_default()
                    / 1000)
                    .min(10000) as u32
            };
            variants::Stage {
                format: ext.clone(),
                rate,
            }
        };
        let mut plans = Vec::new();
        if options.unified {
            // Only restore 48 for torrents created before the two-profile policy.
            for &rate in if options.dual {
                &[160, 64][..]
            } else {
                &[160, 64, 48][..]
            } {
                if ext != "opus" || source.rate != u32::from(rate) {
                    plans.push(Some(rate));
                }
            }
            if ext != "flac" || options.original {
                plans.push(None);
            }
        } else {
            let converting = options.standard && ext == "flac";
            plans.push(converting.then_some(160));
            if let Some(k) = options.compact.filter(|&k| source.tier() > u32::from(k)) {
                plans.push(Some(k))
            }
            if converting && options.original {
                plans.push(None)
            }
        }
        let old = previous.and_then(|(_, v)| v.get(n));
        let pinned = old
            .and_then(|list| {
                list.iter()
                    .find(|v| v.format == ext && v.parents.len() == parents.len())
            })
            .map(|v| old_folder.join(v.name()));
        for k in plans {
            ensure!(
                index < 256,
                "В раздаче больше 256 файлов с учётом всех кодировок"
            );
            let format = if k.is_some() {
                "opus".into()
            } else {
                ext.clone()
            };
            let name = format!("{index:04}.{format}");
            let dest = folder.join(&name);
            if let Some(rate) = k {
                let file = if let Some(v) = old.and_then(|list| {
                    list.iter().find(|v| {
                        v.format == "opus"
                            && v.rate == u32::from(rate)
                            && v.parents.len() == parents.len() + 1
                    })
                }) {
                    crate::quality::link_seed(
                        cache,
                        id,
                        stamp,
                        rate,
                        &old_folder.join(v.name()),
                        &dest,
                    )
                    .await?
                } else {
                    crate::quality::seed_file(
                        cache,
                        id,
                        stamp,
                        pinned.as_deref().unwrap_or(path),
                        rate,
                        &dest,
                        restore,
                    )
                    .await?
                };
                encoded.push(file);
            } else if crate::cue::source(path) != path {
                if !dest.try_exists()? {
                    if let Some(old) = &pinned {
                        crate::quality::copy_private(old, &dest, fs::metadata(old).await?.len())
                            .await?;
                    } else {
                        crate::quality::lossless(path, &dest).await?;
                    }
                }
            } else {
                ensure!(meta.len() > 0, "Пустой исходный файл");
                if !dest.try_exists()? {
                    if let Some(old) = &pinned {
                        // Imported originals already have two links, the maximum for Z-Torrent seeds.
                        if path.starts_with(base.join("downloads")) {
                            crate::quality::copy_private(old, &dest, meta.len()).await?;
                        } else {
                            fs::hard_link(old, &dest).await?;
                        }
                    } else if path.starts_with(base.join("downloads")) {
                        // Same filesystem. Unpublishing removes only this entry.
                        fs::hard_link(path, &dest)
                            .await
                            .context("Не удалось создать ссылку на загрузку")?;
                    } else {
                        crate::quality::copy_private(path, &dest, meta.len()).await?;
                    }
                }
                ensure!(
                    fs::metadata(&dest).await?.len() == meta.len(),
                    "changed original"
                );
            }
            // Download budgets apply to untrusted remote files only.
            let bytes = usize::try_from(fs::metadata(&dest).await?.len())?;
            ensure!(bytes > 0, "Пустой файл раздачи");
            ensure!(crate::cue::current(path, stamp), "source changed");
            let mut history = parents.clone();
            if k.is_some() {
                history.push(source.clone());
            }
            ensure!(history.len() <= 8, "too many encoding stages");
            variants.push(Variant {
                original: history.is_empty(),
                parents: history,
                rate: k.map(u32::from).unwrap_or(source.rate),
                hash: String::new(),
                index,
                bytes,
                format,
            });
            index += 1;
        }
        manifest.push(variants);
    }
    // Numeric audio names sort before both images in BEP 52 file order.
    let artwork = if !options.artwork || index + picture::NAMES.len() > 256 {
        false
    } else if previous.is_some() {
        for name in artwork::pinned(&old_folder)? {
            fs::hard_link(old_folder.join(name), folder.join(name)).await?;
        }
        true
    } else if restore {
        // Never replace a pinned image with newer folder or database art.
        for name in artwork::pinned(&folder)? {
            ensure!(
                folder.join(name).symlink_metadata()?.is_file(),
                "missing approved artwork"
            );
        }
        true
    } else {
        timeout(
            Duration::from_secs(30),
            artwork::write(db.context("artwork database")?, rows, &folder),
        )
        .await
        .context("Таймаут обработки обложки")??
    };
    if artwork {
        index += picture::NAMES.len();
    }
    let mut entries = fs::read_dir(&folder).await?;
    let mut count = 0;
    while let Some(entry) = entries.next_entry().await? {
        ensure!(entry.file_type().await?.is_file(), "unexpected seed entry");
        count += 1;
    }
    ensure!(count == index, "unexpected seed contents");
    let saved = match (prior, db) {
        (Some(hash), Some(db)) => resume::open(db, owner, &dir.path, hash, false).await?,
        _ => None,
    };
    let torrent = match saved {
        Some(torrent) => torrent,
        None => {
            let mut profile = options;
            // Leave room for file paths and playback hints in the 512 KiB manifest.
            if !restore && manifest.iter().flatten().map(|v| v.bytes).sum::<usize>() > 384 << 20 {
                profile.small_pieces = false;
            }
            profile.seed(owner, folder).await?
        }
    };
    let mut album = Album {
        torrent,
        dir,
        encoded,
        artwork,
        variants: manifest,
    };
    let hash = album.hash()?;
    for v in album.variants.iter_mut().flatten() {
        v.hash = hash.clone()
    }
    Ok(album)
}
