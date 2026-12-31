//! A revision is still a patch over live file tags. Keep the provider proposal
//! separately so unlocking one field doesn't require another network request.
use super::*;
use sqlx::SqliteConnection;

const EDITABLE: [&str; 6] = ["title", "artist", "album", "albumArtist", "date", "genre"];

struct Layers {
    provider: String,
    base: Value,
    pins: Value,
}

impl Layers {
    fn load(source: &str, fields: &Value, stored: Option<String>) -> anyhow::Result<Self> {
        if let Some(stored) = stored {
            let mut row: Value = serde_json::from_str(&stored)?;
            return Ok(Self {
                provider: row["provider"].as_str().unwrap().to_owned(),
                base: row["base"].take(),
                pins: row["pins"].take(),
            });
        }
        // Old manual snapshots do not say which fields the owner touched.
        // Preserve them, without claiming their origin is known.
        if matches!(source, "manual" | "siftmesh") {
            let mut pins = json!({});
            let mut base = fields.clone();
            for key in EDITABLE {
                if let Some(value) = base.as_object_mut().unwrap().remove(key) {
                    pins[key] = json!({"value":value,"source":"legacy"});
                }
            }
            return Ok(Self {
                provider: "legacy".into(),
                base,
                pins,
            });
        }
        Ok(Self {
            provider: source.into(),
            base: fields.clone(),
            pins: json!({}),
        })
    }

    fn patch(&self, tags: &Value) -> Value {
        let mut patch = self.base.clone();
        for (k, pin) in self.pins.as_object().unwrap() {
            patch[k] = pin["value"].clone();
        }
        // A changed identity invalidates related IDs only while its override
        // differs from the underlying value. Unlocking restores them together.
        for (key, dependent) in [
            ("artist", &["artistIds", "credits"][..]),
            ("title", &["recording"]),
            ("artist", &["recording"]),
            (
                "albumArtist",
                &["albumArtistIds", "release", "releaseGroup"],
            ),
            ("album", &["release", "releaseGroup"]),
        ] {
            let pin = &self.pins[key];
            if pin.is_null()
                || (pin["source"] == "legacy" && self.provider == "legacy")
                || pin["value"] == *self.base.get(key).unwrap_or(&tags[key])
            {
                continue;
            }
            for &field in dependent {
                if field == "recording" && pin["source"] == "siftmesh" {
                    continue;
                }
                patch[field] = if field == "credits" {
                    json!([])
                } else {
                    json!("")
                };
            }
        }
        patch
    }

    fn describe(&self, tags: &Value, patch: &Value) -> Value {
        let mut result = json!({});
        for key in EDITABLE.into_iter().chain([
            "recording",
            "release",
            "releaseGroup",
            "artistIds",
            "albumArtistIds",
            "disc",
            "track",
            "credits",
        ]) {
            let fallback = self.base.get(key).unwrap_or(&tags[key]);
            let from = if self.base.get(key).is_none() {
                tags["pathSources"][key].as_str().unwrap_or("file")
            } else {
                &self.provider
            };
            let pin = &self.pins[key];
            let source = if patch
                .get(key)
                .is_some_and(|v| v != fallback && v != &pin["value"])
            {
                "dependent"
            } else {
                pin["source"].as_str().unwrap_or(from)
            };
            result[key] = json!({"source":source,"locked":!pin.is_null(),"automatic":fallback,"automaticSource":from,"release":self.base["release"]});
        }
        result
    }
}

const LAYERS: &str = "CASE WHEN l.seq IS NOT NULL THEN json_object('provider',l.provider,'base',json(l.base),'pins',json(l.pins)) END";

pub async fn history(State(s): State<App>, AxPath(id): AxPath<String>) -> Result<Json<Value>> {
    Ok(Json(entries(&s.db, &id).await?))
}
fn snapshot(tags: &Value) -> Value {
    let mut fields = catalog::metadata_fields(tags);
    if let Some(sources) = tags.get("pathSources") {
        fields["pathSources"] = sources.clone();
    }
    fields
}

async fn entries(db: &SqlitePool, id: &str) -> anyhow::Result<Value> {
    let mut tx = db.begin().await?;
    let raw: String = sqlx::query_scalar("SELECT tags FROM files WHERE id=?")
        .bind(id)
        .fetch_one(&mut *tx)
        .await?;
    let tags: Value = serde_json::from_str(&raw)?;
    let rows=sqlx::query_as::<_,(String,i64,String,Option<String>,Option<String>)>(&format!(
        "SELECT r.provider,r.created,r.fields,{LAYERS},l.tags FROM revisions r LEFT JOIN revision_layers l ON l.seq=r.seq WHERE file_id=? ORDER BY r.seq DESC LIMIT 50"))
        .bind(id).fetch_all(&mut *tx).await?;
    let overlay=sqlx::query_scalar::<_,String>("SELECT e.patch FROM embeat_matches e JOIN catalog_files f ON e.file_id=f.id AND e.stamp=f.stamp AND e.revision=(f.metadata->>'revision') WHERE f.id=? AND e.patch<>'{}'")
        .bind(id).fetch_optional(&mut *tx).await?;
    tx.commit().await?;
    let mut list = vec![];
    for (source, created, fields, stored, original) in rows {
        let patch: Value = serde_json::from_str(&fields)?;
        let layers = Layers::load(&source, &patch, stored)?;
        let mut resolved = match original {
            Some(raw) if !list.is_empty() => serde_json::from_str::<Value>(&raw)?,
            _ => snapshot(&tags),
        };
        let provenance = layers.describe(&resolved, &patch);
        resolved
            .as_object_mut()
            .unwrap()
            .extend(patch.as_object().unwrap().clone());
        list.push(
            json!({"source":source,"created":created,"fields":resolved,"provenance":provenance}),
        );
    }
    let file = Layers::load("file", &json!({}), None)?;
    list.push(json!({"source":"file","fields":tags,"provenance":file.describe(&tags,&json!({}))}));
    if let Some(raw) = overlay {
        let patch: Value = serde_json::from_str(&raw)?;
        if EDITABLE.iter().any(|k| patch.get(*k).is_some()) {
            list.insert(0, list[0].clone());
            list[0]["source"] = json!("embeat");
            list[0].as_object_mut().unwrap().remove("created");
        }
        for k in EDITABLE {
            if let Some(v) = patch.get(k) {
                list[0]["fields"][k] = v.clone();
                list[0]["provenance"][k] = json!({"source":"embeat","automaticSource":"embeat","automatic":v,"locked":false});
            }
        }
    }
    Ok(json!(list))
}

pub async fn revise(
    State(s): State<App>,
    AxPath(id): AxPath<String>,
    Json(fields): Json<Value>,
) -> Result<StatusCode> {
    if fields["title"].as_str().is_none_or(|v| v.trim().is_empty()) {
        return Ok(StatusCode::BAD_REQUEST);
    }
    let provider = if fields["provider"] == "musicbrainz" {
        "musicbrainz"
    } else {
        "manual"
    };
    let mut tx = s.db.begin_with("BEGIN IMMEDIATE").await?;
    let status = write(&mut tx, &id, fields["revision"].as_i64(), provider, &fields).await?;
    if status == StatusCode::NO_CONTENT {
        tx.commit().await?;
        s.mesh.wake.notify_one();
    }
    Ok(status)
}

// All callers hold an immediate transaction, including album and mesh writes.
pub(super) async fn write(
    conn: &mut SqliteConnection,
    id: &str,
    expected: Option<i64>,
    source: &str,
    input: &Value,
) -> anyhow::Result<StatusCode> {
    let Some((raw, current, previous, stored)) =
        sqlx::query_as::<_, (String, String, String, Option<String>)>(&format!(
            "SELECT f.tags,f.metadata,coalesce(r.fields,'{{}}'),{LAYERS}
         FROM catalog_files f LEFT JOIN revisions r ON r.seq=(f.metadata->>'revision')
         LEFT JOIN revision_layers l ON l.seq=r.seq WHERE f.id=?"
        ))
        .bind(id)
        .fetch_optional(&mut *conn)
        .await?
    else {
        return Ok(StatusCode::CONFLICT);
    };
    let tags: Value = serde_json::from_str(&raw)?;
    let current: Value = serde_json::from_str(&current)?;
    if expected.is_some_and(|v| current["revision"] != v) {
        return Ok(StatusCode::CONFLICT);
    }
    let mut layers = Layers::load(
        current["source"].as_str().unwrap(),
        &serde_json::from_str(&previous)?,
        stored,
    )?;
    let patch = catalog::metadata_fields(input);
    let proposal = source == "musicbrainz" && input.get("proposal").is_some();
    if proposal {
        let base = catalog::metadata_fields(&input["proposal"]);
        if base["title"].as_str().is_none_or(str::is_empty) {
            return Ok(StatusCode::BAD_REQUEST);
        }
        layers.base = base;
        layers.provider = source.into();
    }
    if source == "manual" || source == "siftmesh" || proposal {
        for name in ["manualFields", "autoFields", "embeatFields"] {
            if let Some(keys) = input.get(name)
                && keys.as_array().is_none_or(|keys| {
                    keys.iter()
                        .any(|k| !EDITABLE.contains(&k.as_str().unwrap_or("")))
                })
            {
                return Ok(StatusCode::BAD_REQUEST);
            }
        }
        for key in EDITABLE {
            let flag = |name: &str| {
                input[name]
                    .as_array()
                    .is_some_and(|keys| keys.iter().any(|k| k == key))
            };
            if flag("embeatFields")
                && (flag("manualFields") || flag("autoFields") || key == "albumArtist")
            {
                return Ok(StatusCode::BAD_REQUEST);
            }
            if flag("autoFields") {
                if flag("manualFields") {
                    return Ok(StatusCode::BAD_REQUEST);
                }
                layers.pins.as_object_mut().unwrap().remove(key);
            } else if flag("manualFields")
                || flag("embeatFields")
                || (input.get("manualFields").is_none()
                    && patch.get(key).is_some()
                    && (source == "siftmesh" || patch[key] != current[key]))
            {
                if patch.get(key).is_none() {
                    return Ok(StatusCode::BAD_REQUEST);
                }
                if source == "siftmesh"
                    && !layers.pins[key].is_null()
                    && layers.pins[key]["source"] != "siftmesh"
                {
                    return Ok(StatusCode::CONFLICT);
                }
                let origin = if flag("embeatFields") {
                    "embeat"
                } else if proposal {
                    "manual"
                } else {
                    source
                };
                layers.pins[key] = json!({"value":patch[key],"source":origin});
            }
        }
    } else {
        layers.base = patch;
        // A release can confirm the recording without listing all local artists.
        if let (Some(artist), Some(album_artist)) = (
            layers.base["artist"].as_str(),
            layers.base["albumArtist"].as_str(),
        ) && artists::lead_only(&tags, artist, album_artist)
            && layers.base["credits"]
                .as_array()
                .is_none_or(|cs| cs.len() <= 1)
        {
            for key in ["artist", "artistIds", "credits"] {
                layers.base.as_object_mut().unwrap().remove(key);
            }
        }
        layers.provider = source.into();
    }
    let resolved = layers.patch(&tags);
    if matches!(source, "manual" | "musicbrainz")
        && resolved
            .get("title")
            .unwrap_or(&tags["title"])
            .as_str()
            .is_none_or(|v| v.trim().is_empty())
    {
        return Ok(StatusCode::BAD_REQUEST);
    }
    let seq = sqlx::query(
        "INSERT INTO revisions(file_id,provider,external_id,fields,author) VALUES(?,?,?,?,?)",
    )
    .bind(id)
    .bind(if source == "reverted" {
        "manual"
    } else {
        source
    })
    .bind(
        resolved
            .get("recording")
            .unwrap_or(&tags["recording"])
            .as_str(),
    )
    .bind(resolved.to_string())
    .bind(if source == "auto" { "SideB" } else { "owner" })
    .execute(&mut *conn)
    .await?
    .last_insert_rowid();
    sqlx::query("INSERT INTO revision_layers(seq,base,provider,pins,tags) VALUES(?,?,?,?,?)")
        .bind(seq)
        .bind(layers.base.to_string())
        .bind(layers.provider)
        .bind(layers.pins.to_string())
        .bind(snapshot(&tags).to_string())
        .execute(&mut *conn)
        .await?;
    Ok(StatusCode::NO_CONTENT)
}

#[cfg(test)]
mod tests {
    use super::*;
    async fn db() -> anyhow::Result<SqlitePool> {
        let db = SqlitePool::connect("sqlite::memory:").await?;
        catalog::init(&db).await?;
        sqlx::query("INSERT INTO files(id,path,stamp,tags) VALUES('a','file','v1',?)")
            .bind(json!({"title":"Raw","artist":"Group","album":"Old","genre":"Rock","recording":"id"}).to_string()).execute(&db).await?;
        Ok(db)
    }
    async fn apply(
        db: &SqlitePool,
        revision: i64,
        source: &str,
        value: Value,
    ) -> anyhow::Result<StatusCode> {
        let mut tx = db.begin_with("BEGIN IMMEDIATE").await?;
        let code = write(&mut tx, "a", Some(revision), source, &value).await?;
        tx.commit().await?;
        Ok(code)
    }
    #[tokio::test]
    async fn embeat_choice_only_pins_selected_fields() -> anyhow::Result<()> {
        let db = db().await?;
        assert_eq!(apply(&db,0,"manual",json!({"album":"Selected","artist":"Other","manualFields":[],"embeatFields":["album"]})).await?, StatusCode::NO_CONTENT);
        let list = entries(&db, "a").await?;
        assert_eq!(list[0]["fields"]["artist"], "Group");
        assert_eq!(list[0]["fields"]["recording"], "id");
        assert_eq!(list[0]["provenance"]["album"]["source"], "embeat");
        assert_eq!(
            apply(
                &db,
                1,
                "manual",
                json!({"manualFields":[],"autoFields":["album"]})
            )
            .await?,
            StatusCode::NO_CONTENT
        );
        assert_eq!(entries(&db, "a").await?[0]["fields"]["album"], "Old");
        Ok(())
    }
    #[tokio::test]
    async fn path_backfill_preserves_pins_and_field_origins() -> anyhow::Result<()> {
        let db = db().await?;
        sqlx::query("UPDATE files SET path=?,tags=?")
          .bind("Greg Howe - Sound Proof/03 - Tell Me Something Good.flac")
          .bind(json!({"artist":"","album":"","track":"","title":"03 - Tell Me Something Good","titleFromFilename":true}).to_string())
          .execute(&db).await?;
        assert_eq!(
            apply(&db, 0, "manual", json!({"artist":"Pinned"})).await?,
            StatusCode::NO_CONTENT
        );
        catalog::init(&db).await?;
        let current = entries(&db, "a").await?;
        assert_eq!(current[0]["fields"]["artist"], "Pinned");
        assert_eq!(
            current[0]["provenance"]["artist"]["automaticSource"],
            "folder"
        );
        assert_eq!(current[0]["provenance"]["title"]["source"], "filename");
        assert_eq!(current[0]["fields"]["title"], "Tell Me Something Good");
        assert_eq!(current[0]["fields"]["track"], "3");
        assert_eq!(current[0]["fields"]["album"], "Sound Proof");
        let read =
            || sqlx::query_scalar::<_, String>("SELECT metadata FROM catalog_files").fetch_one(&db);
        let before = read().await?;
        let meta: Value = serde_json::from_str(&before)?;
        assert!(meta["pathSources"]["artist"].is_null());
        assert_eq!(meta["pathSources"]["album"], "folder");
        catalog::init(&db).await?;
        assert_eq!(read().await?, before);
        assert_eq!(
            apply(
                &db,
                1,
                "deezer",
                json!({"album":"Sound Proof","title":"Tell Me Something Good","release":"deezer:1"})
            )
            .await?,
            StatusCode::NO_CONTENT
        );
        let meta: Value = serde_json::from_str(&read().await?)?;
        assert_eq!(meta["artist"], "Pinned");
        assert_eq!(meta["pathSources"], json!({"track":"filename"}));
        Ok(())
    }

    #[tokio::test]
    async fn locks_and_clears_survive_rescan_provider_and_unlock() -> anyhow::Result<()> {
        let db = db().await?;
        assert_eq!(
            apply(
                &db,
                0,
                "manual",
                json!({"title":"Raw","artist":"Group","genre":"","manualFields":["artist","genre"]})
            )
            .await?,
            StatusCode::NO_CONTENT
        );
        sqlx::query(
            "UPDATE files SET stamp='v2',tags=json_set(tags,'$.artist','Other','$.title','Rescan')",
        )
        .execute(&db)
        .await?;
        let list = entries(&db, "a").await?;
        assert_eq!(list[0]["fields"]["title"], "Rescan");
        assert_eq!(list[0]["fields"]["artist"], "Group");
        assert_eq!(list[0]["provenance"]["artist"]["automatic"], "Other");
        assert_eq!(
            apply(&db, 0, "manual", json!({"title":"Old edit"})).await?,
            StatusCode::CONFLICT
        );
        assert_eq!(
            apply(&db, 1, "siftmesh", json!({"artist":"Wrong"})).await?,
            StatusCode::CONFLICT
        );
        assert_eq!(
            apply(
                &db,
                1,
                "itunes",
                json!({"genre":"Pop","title":"Provider","artist":"Group","recording":"itunes:1"})
            )
            .await?,
            StatusCode::NO_CONTENT
        );
        let list = entries(&db, "a").await?;
        assert_eq!(list[0]["fields"]["genre"], "");
        assert_eq!(list[0]["provenance"]["genre"]["source"], "manual");
        assert_eq!(list[0]["provenance"]["title"]["source"], "itunes");
        assert_eq!(list[0]["provenance"]["album"]["source"], "file");
        assert_eq!(
            apply(&db, 2, "manual", json!({"autoFields":["genre"]})).await?,
            StatusCode::NO_CONTENT
        );
        let list = entries(&db, "a").await?;
        assert_eq!(list[0]["fields"]["genre"], "Pop");
        assert_eq!(list[0]["provenance"]["artist"]["locked"], true);
        assert_eq!(list[1]["fields"]["genre"], "");
        assert_eq!(
            apply(&db, 3, "reverted", json!({})).await?,
            StatusCode::NO_CONTENT
        );
        let list = entries(&db, "a").await?;
        assert_eq!(list[0]["fields"]["title"], "Rescan");
        assert_eq!(list[0]["fields"]["artist"], "Group");
        assert_eq!(list[0]["fields"]["genre"], "Rock");
        Ok(())
    }
    #[tokio::test]
    async fn provider_preview_with_manual_edits_and_legacy_history() -> anyhow::Result<()> {
        let db = db().await?;
        sqlx::query("INSERT INTO revisions(file_id,provider,fields) VALUES('a','manual','{\"title\":\"Legacy\"}')").execute(&db).await?;
        let input = json!({"proposal":{"artist":"New","title":"Provider","recording":"mb"},"genre":"Jazz","manualFields":["genre"]});
        assert_eq!(
            apply(&db, 1, "musicbrainz", input).await?,
            StatusCode::NO_CONTENT
        );
        let list = entries(&db, "a").await?;
        assert_eq!(list[0]["fields"]["title"], "Legacy");
        assert_eq!(list[0]["provenance"]["title"]["source"], "legacy");
        assert_eq!(list[0]["provenance"]["artist"]["source"], "musicbrainz");
        assert_eq!(list[0]["provenance"]["genre"]["source"], "manual");
        assert_eq!(
            apply(&db, 2, "manual", json!({"autoFields":["title"]})).await?,
            StatusCode::NO_CONTENT
        );
        assert_eq!(entries(&db, "a").await?[0]["fields"]["title"], "Provider");
        Ok(())
    }
}
