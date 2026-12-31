use super::*;
use sideb_recommendations::{Index, Profile, Request as Wave, Track};
use std::time::SystemTime;

#[derive(Default)]
pub struct Catalog {
    version: Option<i64>,
    tracks: Arc<[Track]>,
    sound: Option<(SystemTime, Arc<Index>)>,
}

impl Catalog {
    async fn load(&mut self, s: &Server) -> Result<()> {
        let mut tx = s.db.begin().await?;
        let version: i64 = sqlx::query_scalar("SELECT version FROM catalog_state")
            .fetch_one(&mut *tx)
            .await?;
        if self.version != Some(version) {
            let rows = sqlx::query_scalar::<_, String>(
                "SELECT json_set(playback,'$.id',id,'$.albumKey',edition,
                 '$.groupArtist',album_credit,'$.originalAlbum',original_album) FROM player_tracks",
            )
            .fetch_all(&mut *tx)
            .await?;
            let mut tracks = rows
                .into_iter()
                .map(|row| serde_json::from_str(&row))
                .collect::<serde_json::Result<Vec<Value>>>()?;
            artists::resolve(&mut tx, &mut tracks).await?;
            self.tracks = tracks
                .into_iter()
                .map(serde_json::from_value)
                .collect::<serde_json::Result<Vec<Track>>>()?
                .into();
            self.version = Some(version);
        }
        tx.commit().await?;
        let path = s.data.join("lab.json");
        let modified = tokio::fs::metadata(&path)
            .await
            .and_then(|m| m.modified())
            .ok();
        if self.sound.as_ref().map(|(stamp, _)| *stamp) != modified {
            self.sound = match modified {
                None => None,
                Some(stamp) => {
                    tokio::task::spawn_blocking(move || {
                        let bytes = std::fs::read(path).ok()?;
                        serde_json::from_slice(&bytes)
                            .ok()
                            .map(|index| (stamp, Arc::new(index)))
                    })
                    .await?
                }
            };
        }
        Ok(())
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Selection {
    mode: usize,
    seed: u32,
    limit: usize,
    #[serde(default)]
    recent: Vec<String>,
    anchor: Option<String>,
    current: Option<String>,
    #[serde(default)]
    change: bool,
    #[serde(default)]
    skipped: std::collections::HashSet<String>,
    discovery: Option<u8>,
    target_energy: Option<f64>,
}

// Resolve identities and preferences here so thin clients need no copy of the sound index.
pub async fn recommend(State(s): State<App>, Json(q): Json<Selection>) -> Result<Response> {
    if q.mode > 4
        || !(1..=100).contains(&q.limit)
        || q.recent.len() > 10000
        || q.skipped.len() > 5
        || q.discovery.is_some_and(|n| n > 100)
        || q.target_energy.is_some_and(|n| !(0.0..=1.0).contains(&n))
    {
        return Ok(StatusCode::BAD_REQUEST.into_response());
    }
    let raw: String = sqlx::query_scalar("SELECT state FROM listener WHERE id=1")
        .fetch_one(&s.db)
        .await?;
    let projected = profile(&s.db, &raw).await?;
    let (tracks, sound) = {
        let mut catalog = s.recommendations.lock().await;
        catalog.load(&s).await?;
        (
            catalog.tracks.clone(),
            catalog.sound.as_ref().map(|(_, index)| index.clone()),
        )
    };
    tokio::task::spawn_blocking(move || -> Result<Response> {
        let ids: std::collections::HashMap<_, _> =
            tracks.iter().map(|t| (t.id.as_str(), t)).collect();
        let recent = q
            .recent
            .iter()
            .filter_map(|id| ids.get(id.as_str()).copied().cloned())
            .collect();
        let anchor = q
            .anchor
            .as_ref()
            .and_then(|id| ids.get(id.as_str()).copied().cloned());
        if q.anchor.is_some() && anchor.is_none() {
            return Ok(StatusCode::NOT_FOUND.into_response());
        }
        let request = Wave {
            profile: Profile {
                taste: projected.taste,
                dates: projected.dates,
                model: projected.model,
                less_artists: projected.less_artists,
                albums: projected.albums,
            },
            recent,
            anchor,
            current: q.current,
            change: q.change,
            skipped: q.skipped,
            mode: q.mode,
            seed: q.seed,
            limit: q.limit,
            discovery: q.discovery,
            target_energy: q.target_energy,
            start_station: true,
            now: std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)?
                .as_millis() as u64,
            ..Default::default()
        };
        let result: Vec<_> = request
            .rank_with(&tracks, sound.as_deref())
            .into_iter()
            .map(|p| {
                json!({
                    "id":tracks[p.index].id, "reason":p.reason,
                    "context":p.context, "score":p.score
                })
            })
            .collect();
        Ok(Json(result).into_response())
    })
    .await?
}

#[tokio::test]
async fn cached_catalog_tracks_revisions_and_index_removal() -> anyhow::Result<()> {
    let dir = tempfile::tempdir()?;
    let s = jobs::test_app(dir.path(), vec![]).await?;
    std::fs::create_dir(&s.data)?;
    let path = s.data.join("lab.json");
    std::fs::write(&path, r#"{"ids":[],"rankings":{}}"#)?;
    let mut cache = Catalog::default();
    cache.load(&s).await.unwrap();
    assert!(cache.tracks.is_empty() && cache.sound.is_some());
    sqlx::query("INSERT INTO files(id,path,stamp,tags) VALUES('a','/song','1',?)")
        .bind(json!({"artist":"Band","album":"Album","albumArtist":"","title":"Track"}).to_string())
        .execute(&s.db)
        .await?;
    cache.load(&s).await.unwrap();
    let tracks = cache.tracks.clone();
    assert_eq!(tracks[0].group_artist.as_deref(), Some("Band"));
    std::fs::remove_file(path)?;
    cache.load(&s).await.unwrap();
    assert!(Arc::ptr_eq(&tracks, &cache.tracks) && cache.sound.is_none());
    sqlx::query("UPDATE files SET available=0")
        .execute(&s.db)
        .await?;
    cache.load(&s).await.unwrap();
    assert!(cache.tracks.is_empty());
    Ok(())
}
