use super::*;

#[test]
fn published_neighbours_supplement_local_hits_without_duplicates() -> Result<()> {
    let c = Config {
        source: "mac".into(),
        peer: "nas",
        socket: PathBuf::new(),
    };
    let seed = document("mac", "seed");
    let local_id = document("mac", "local");
    let local = HashMap::from([(local_id.clone(), "local".into())]);
    let hash = "a".repeat(64);
    let hit = |n: u32| {
        let id = document("nas", &n.to_string());
        json!({"id":id,"recording_ids":[id],"fields":{"variants":json!([{"hash":hash,"index":n,"format":"flac","rate":0,"bytes":100,"original":true}]).to_string()}})
    };
    let reply = |hits: Vec<Value>| json!({"grouped":true,"partial":false,"hits":hits});
    let local_hit = json!({"id":local_id,"recording_ids":[local_id]});
    let mut duplicate = hit(9);
    duplicate["recording_ids"] = json!([duplicate["id"], local_id]);
    let mut same = hit(10);
    same["recording_ids"] = json!([same["id"], seed]);
    let mut invalid = hit(11);
    invalid["fields"]["variants"] = Value::Null;
    let mut picks = WavePicks::default();
    picks.collect(&c, &seed, &local, &reply(vec![local_hit.clone()]), false)?;
    assert!(picks.remote.is_empty());
    let mut extra = vec![local_hit, duplicate, same, invalid, hit(256), hit(0)];
    extra.extend((0..9).map(hit));
    picks.collect(&c, &seed, &local, &reply(extra), true)?;
    picks.finish();
    assert_eq!(picks.order[0], "local");
    assert_eq!(picks.order.len(), 1 + REMOTE_TARGET);
    assert_eq!(picks.remote.len(), REMOTE_TARGET);
    for i in 0..REMOTE_TARGET {
        let key = document("nas", &i.to_string());
        assert_eq!(picks.order[i + 1], key);
        assert_eq!(picks.offers[&key].version(), format!("{hash}-{i}"));
    }
    Ok(())
}

#[test]
fn wave_diversifies_across_both_searches() -> Result<()> {
    let c = Config {
        source: "mac".into(),
        peer: "nas",
        socket: PathBuf::new(),
    };
    let hit = |n: u32| {
        let id = document("nas", &n.to_string());
        let hash = format!("{:064x}", n / 4);
        json!({"id":id,"recording_ids":[id],"fields":{"variants":json!([{"hash":hash,"index":n,"format":"flac","rate":0,"bytes":100,"original":true}]).to_string()}})
    };
    let mut picks = WavePicks::default();
    for (end, published) in [(4, false), (12, true)] {
        let reply = json!({"hits":(0..end).map(hit).collect::<Vec<_>>()});
        picks.collect(&c, "seed", &HashMap::new(), &reply, published)?;
    }
    picks.finish();
    assert_eq!(
        picks.order,
        [0, 1, 4, 5, 8, 9].map(|i| document("nas", &i.to_string()))
    );
    assert_eq!(picks.offers.len(), 6);
    assert!(picks.order.iter().all(|id| picks.offers.contains_key(id)));
    Ok(())
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn only_middle_file() -> Result<()> {
    let root = tempfile::tempdir()?;
    let root = root.path().canonicalize()?;
    let mut files = vec![];
    for i in 0..3 {
        let path = if i == 1 {
            fs::create_dir(root.join("downloads")).await?;
            root.join("downloads/track.flac")
        } else {
            root.join(format!("{i}.flac"))
        };
        fs::write(&path, vec![i as u8; 500_001 + i]).await?;
        files.push((
            document("nas", &i.to_string()),
            path.display().to_string(),
            catalog::file_stamp(&path.metadata()?)?,
            String::new(),
        ));
    }
    let dht = std::env::var("SIDEB_TEST_PUBLIC_DHT").as_deref() == Ok("1");
    let owner = client(&root, dht, false, 0).await?;
    let seed = publish(&root, &files, &owner, Profiles::default(), None).await?;
    use std::os::unix::fs::MetadataExt;
    for (i, row) in files.iter().enumerate() {
        let pin = seed.dir.path.join(format!("album/{i:04}.flac"));
        let original = fs::metadata(&row.1).await?;
        assert_eq!(pin.metadata()?.ino() == original.ino(), i == 1);
        assert_eq!(original.nlink(), if i == 1 { 2 } else { 1 });
    }
    let discovery = std::env::var("SIDEB_TEST_DISCOVERY").as_deref() == Ok("1");
    let peers = if discovery {
        ensure!(dht, "public DHT needs to be enabled");
        tokio::time::sleep(Duration::from_secs(30)).await;
        vec![]
    } else {
        vec![SocketAddr::from((
            [127, 0, 0, 1],
            owner.local_addr().port(),
        ))]
    };
    let result = timeout(
        Duration::from_secs(65),
        transfer::receive(
            &root,
            &seed.variants[1][0],
            "selected",
            tokio::sync::watch::channel(Default::default()).0,
            dht,
            peers,
        ),
    )
    .await??;
    assert_eq!(fs::read(result).await?, vec![1; 500_002]);
    assert_eq!(seed.torrent.status()?.uploaded_bytes, 500_002);
    if !dht {
        // No discovery or supplied peer on the next track.
        let next = timeout(
            Duration::from_secs(5),
            transfer::receive(
                &root,
                &seed.variants[2][0],
                "next",
                tokio::sync::watch::channel(Default::default()).0,
                false,
                vec![],
            ),
        )
        .await??;
        assert_eq!(fs::read(next).await?, vec![2; 500_003]);
        assert_eq!(seed.torrent.status()?.uploaded_bytes, 1_000_005);
    }
    seed.torrent.remove().await?;
    seed.release().await?;
    assert_eq!(fs::read(&files[1].1).await?, vec![1; 500_002]);
    assert_eq!(fs::metadata(&files[1].1).await?.nlink(), 1);
    Ok(())
}
#[tokio::test]
async fn restore_catalog_reuses_groups_until_recordings_change() -> Result<()> {
    let db = sqlx::SqlitePool::connect("sqlite::memory:").await?;
    catalog::init(&db).await?;
    sqlx::raw_sql(
        r#"
        INSERT INTO files(id,path,stamp,tags) VALUES
          ('b','/b.flac','1','{"artist":"X","album":"A","track":2}'),
          ('a','/a.flac','1','{"artist":"X","album":"A","track":1}');
        INSERT INTO album_seeds(hash,members) VALUES('seed','[]');
    "#,
    )
    .execute(&db)
    .await?;
    let mut catalog = RestoreCatalog::default();
    let original = album_rows(&db, "a", false).await?;
    assert_eq!(catalog.album(&db, "a").await?, original);
    let version = catalog.version;
    sqlx::query("UPDATE album_seeds SET ready=1")
        .execute(&db)
        .await?;
    assert_eq!(catalog.album(&db, "a").await?, original);
    assert_eq!(catalog.version, version);
    sqlx::query("UPDATE files SET path='/moved.flac' WHERE id='a'")
        .execute(&db)
        .await?;
    assert_eq!(catalog.album(&db, "a").await?[0].1, "/moved.flac");
    sqlx::query("UPDATE files SET stamp='2' WHERE id='b'")
        .execute(&db)
        .await?;
    assert_ne!(members(&catalog.album(&db, "a").await?), members(&original));
    sqlx::query(
        r#"INSERT INTO revisions(file_id,provider,fields) VALUES('b','test','{"track":0}')"#,
    )
    .execute(&db)
    .await?;
    assert!(catalog.album(&db, "a").await.is_err());
    assert_eq!(
        catalog.album(&db, "b").await?,
        album_rows(&db, "b", false).await?
    );
    Ok(())
}

#[tokio::test]
async fn only_published_release_members() -> Result<()> {
    let db = sqlx::SqlitePool::connect("sqlite::memory:").await?;
    catalog::init(&db).await?;
    for (id, album, release, artist) in [
        ("a", "Original", "r1", "A"),
        ("b", "Original", "r1", "B"),
        ("c", "Original", "r2", "A"),
        ("d", "", "", "A"),
        ("e", "", "", "A"),
        ("f", "Bootleg", "", "A"),
        ("g", "Bootleg", "", "B"),
        ("h", "Bootleg", "", "A"),
    ] {
        let tags = json!({"album":album,"release":release,"artist":artist,"title":id});
        sqlx::query("INSERT INTO files(id,path,stamp,tags) VALUES (?,?,?,?)")
            .bind(id)
            .bind(format!("/fixture/{id}.flac"))
            .bind("stamp")
            .bind(tags.to_string())
            .execute(&db)
            .await?;
    }
    for (id, expected) in [
        ("a", vec!["a", "b"]),
        ("d", vec!["d"]),
        ("f", vec!["f", "h"]),
    ] {
        let group = rows(&db, "mac", &document("mac", id)).await?;
        assert_eq!(
            group.into_iter().map(|r| r.0).collect::<Vec<_>>(),
            expected.iter().map(|k| k.to_string()).collect::<Vec<_>>()
        );
    }
    assert!(rows(&db, "mac", &document("nas", "a")).await.is_err());
    assert!(rows(&db, "mac", "/etc/passwd").await.is_err());
    Ok(())
}
