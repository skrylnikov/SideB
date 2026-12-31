use anyhow::{Context, Result, ensure};
use serde_json::{Value, json};
mod catalog;
#[cfg(feature = "duckdb")]
mod embeat;
use sideb_catalogs::{Catalog, Source};
use sideb_musicbrainz::MusicBrainz;
use sideb_sdk::{Edition, MetadataProvider};
use siftmesh::mesh::bridge::{Lookup, serve, source};
use std::{env, path::Path, time::Duration};

fn clean(s: &str) -> String {
    s.split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .to_lowercase()
}

fn unique<'a>(rows: &'a [Edition], query: &Lookup) -> Result<Option<&'a Edition>> {
    let mut found = rows.iter().filter(|e| match query {
        Lookup::Track { .. } => false,
        Lookup::Id { release } => e.release == *release,
        Lookup::Album {
            artist,
            album,
            count,
        } => {
            clean(&e.album_artist) == clean(artist)
                && clean(&e.album) == clean(album)
                && (e.count == 0 || e.count == *count as u64)
        }
    });
    let candidate = found.next();
    ensure!(found.next().is_none(), "ambiguous release");
    Ok(candidate)
}

type Provider = (&'static str, Box<dyn MetadataProvider>);

async fn remote(
    name: &str,
    provider: &dyn MetadataProvider,
    query: &Lookup,
) -> Result<Option<Value>> {
    let id = match query {
        Lookup::Track { .. } => return Ok(None),
        Lookup::Id { release } => release.clone(),
        Lookup::Album { artist, album, .. } => {
            let q = if name == "musicbrainz" {
                format!("artist:{} AND release:{}", json!(artist), json!(album))
            } else {
                json!([artist, album]).to_string()
            };
            let rows = provider.editions(&q, false).await?;
            if rows.len() >= 20 {
                return Ok(None);
            }
            let Some(e) = unique(&rows, query)? else {
                return Ok(None);
            };
            ensure!(source(&e.release) == Some(name), "invalid provider ID");
            if !e.tracks.is_empty() && catalog::validate(e).is_ok() {
                return Ok(Some(json!(e)));
            }
            e.release.clone()
        }
    };
    ensure!(source(&id) == Some(name), "wrong source");
    let rows = provider.editions(&id, true).await?;
    Ok(unique(&rows, query)?
        .filter(|e| e.release == id && catalog::validate(e).is_ok())
        .map(|e| json!(e)))
}

async fn resolve(
    db: &rusqlite::Connection,
    providers: &[Provider],
    query: Lookup,
) -> Result<Option<Value>> {
    if matches!(query, Lookup::Track { .. }) {
        return Ok(None);
    }
    if let Some(row) = catalog::lookup(db, &query)? {
        eprintln!("{}", json!({"event":"local_hit"}));
        return Ok(Some(row));
    }
    let token = serde_json::to_string(&query)?;
    db.execute("DELETE FROM misses WHERE expires<=unixepoch()", [])?;
    for (name, provider) in providers {
        if let Lookup::Id { release } = &query
            && source(release) != Some(*name)
        {
            continue;
        }
        if db.query_row(
            "SELECT EXISTS(SELECT 1 FROM misses WHERE provider=? AND query=?)",
            rusqlite::params![name, token],
            |r| r.get::<_, bool>(0),
        )? {
            continue;
        }
        let result = tokio::time::timeout(
            Duration::from_secs(6),
            remote(name, provider.as_ref(), &query),
        )
        .await
        .map_err(anyhow::Error::from)
        .and_then(|v| v);
        eprintln!(
            "{}",
            json!({"provider":name,"event":match &result{Ok(Some(_))=>"hit",Ok(None)=>"miss",Err(_)=>"error"}})
        );
        match result {
            Ok(Some(value)) => return Ok(Some(value)),
            Ok(None) => {
                db.execute(
                    "INSERT OR REPLACE INTO misses VALUES(?,?,unixepoch()+300)",
                    rusqlite::params![name, token],
                )?;
            }
            Err(_) => {}
        }
    }
    Ok(None)
}

#[tokio::main(flavor = "current_thread")]
async fn main() -> Result<()> {
    let mut args = env::args_os().skip(1);
    let key = args
        .next()
        .context("usage: siftmesh-bridge KEY [HOLDER ...] | import DB < editions.jsonl")?;
    if key == "keygen" {
        let path = args.next().context("missing key path")?;
        ensure!(args.next().is_none(), "unexpected arguments");
        println!("{}", siftmesh::mesh::bridge::keygen(Path::new(&path))?);
        return Ok(());
    }
    if key == "import" {
        let path = args.next().context("missing catalog path")?;
        ensure!(args.next().is_none(), "unexpected arguments");
        let n = catalog::import(
            &mut catalog::open(Path::new(&path))?,
            std::io::stdin().lock(),
        )?;
        println!("{}", json!({"imported":n}));
        return Ok(());
    }
    let file = env::var_os("BRIDGE_DB");
    let mut db = catalog::open(Path::new(file.as_deref().unwrap_or(":memory:".as_ref())))?;
    if let Some(path) = env::var_os("BRIDGE_CATALOG") {
        ensure!(file.is_none(), "select BRIDGE_DB or BRIDGE_CATALOG");
        let local: Vec<Edition> =
            serde_json::from_reader(std::io::BufReader::new(std::fs::File::open(path)?))?;
        let tx = db.transaction()?;
        for e in local {
            catalog::put(&tx, &e)?;
        }
        tx.commit()?;
    }
    let mut names = db
        .prepare("SELECT DISTINCT provider FROM releases")?
        .query_map([], |r| r.get::<_, String>(0))?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    let mut providers: Vec<Provider> = vec![];
    ensure!(
        env::var_os("BRIDGE_PROVIDERS").is_none() || env::var_os("BRIDGE_CONTACT").is_some(),
        "set BRIDGE_CONTACT to enable API providers"
    );
    if let Ok(contact) = env::var("BRIDGE_CONTACT") {
        ensure!(!contact.trim().is_empty(), "empty contact");
        let client = reqwest::Client::builder()
            .user_agent(format!("SiftMeshBridge/0.1 ({contact})"))
            .redirect(reqwest::redirect::Policy::none())
            .timeout(Duration::from_secs(8))
            .build()?;
        for name in env::var("BRIDGE_PROVIDERS")
            .unwrap_or_else(|_| "musicbrainz".into())
            .split_whitespace()
        {
            let plugin: Provider = match name {
                "musicbrainz" => ("musicbrainz", Box::new(MusicBrainz::new(client.clone()))),
                "itunes" => (
                    "itunes",
                    Box::new(Catalog::new(client.clone(), Source::Itunes)),
                ),
                "deezer" => (
                    "deezer",
                    Box::new(Catalog::new(client.clone(), Source::Deezer)),
                ),
                "lastfm" => (
                    "lastfm",
                    Box::new(Catalog::new(
                        client.clone(),
                        Source::Lastfm(
                            env::var("LASTFM_API_KEY")
                                .ok()
                                .filter(|v| !v.trim().is_empty())
                                .context("missing LASTFM_API_KEY")?,
                        ),
                    )),
                ),
                _ => anyhow::bail!("unknown provider"),
            };
            ensure!(
                !providers.iter().any(|(n, _)| *n == name),
                "duplicate provider"
            );
            names.push(name.to_owned());
            providers.push(plugin);
        }
    }
    let index = env::var_os("EMBEAT_INDEX");
    #[cfg(feature = "duckdb")]
    let tracks = index
        .as_deref()
        .map(|dir| embeat::open(Path::new(dir)))
        .transpose()?;
    #[cfg(not(feature = "duckdb"))]
    ensure!(index.is_none(), "EMBEAT_INDEX requires --features duckdb");
    ensure!(
        env::var_os("BRIDGE_EMBEAT").is_none(),
        "remove BRIDGE_EMBEAT and set EMBEAT_INDEX to the packed dataset directory"
    );
    if index.is_some() {
        names.push("embeat".into());
    }
    names.sort();
    names.dedup();
    ensure!(!names.is_empty(), "set BRIDGE_CONTACT or supply a catalog");
    serve(
        Path::new(&key),
        &args.collect::<Vec<_>>(),
        names,
        |q| async {
            #[cfg(feature = "duckdb")]
            if let (Some(db), Lookup::Track { track }) = (&tracks, &q) {
                return embeat::lookup(db.clone(), track.clone()).await;
            }
            resolve(&db, &providers, q).await
        },
    )
    .await
}

#[cfg(test)]
mod tests {
    use super::*;
    use sideb_sdk::{Recording, Search};
    struct Fixture(bool);
    impl MetadataProvider for Fixture {
        fn editions<'a>(&'a self, _: &'a str, _: bool) -> Search<'a, Edition> {
            Box::pin(async move {
                if !self.0 {
                    return Ok(vec![]);
                }
                Ok(vec![serde_json::from_value(
                    json!({"release":"deezer:1","album":"Test","albumArtist":"Artist","albumArtistIds":"","releaseGroup":"","country":"","date":"","label":"","count":1,"tracks":[{"title":"Test","recording":"deezer:2","artist":"Artist","artistIds":"","disc":"1","track":"1","seconds":120}]}),
                )?])
            })
        }
        fn recordings<'a>(&'a self, _: &'a str) -> Search<'a, Recording> {
            unreachable!()
        }
    }

    #[tokio::test]
    async fn miss_is_scoped_to_one_provider() -> Result<()> {
        let db = catalog::open(Path::new(":memory:"))?;
        let providers: Vec<Provider> = vec![
            ("itunes", Box::new(Fixture(false))),
            ("deezer", Box::new(Fixture(true))),
        ];
        let query = Lookup::Album {
            artist: "Artist".into(),
            album: "Test".into(),
            count: 1,
        };
        for _ in 0..2 {
            assert_eq!(
                resolve(&db, &providers, query.clone()).await?.unwrap()["release"],
                "deezer:1"
            );
        }
        assert_eq!(
            db.query_row("SELECT provider FROM misses", [], |r| r.get::<_, String>(0))?,
            "itunes"
        );
        Ok(())
    }
}
