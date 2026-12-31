//! Private music credits. A roster is evidence of membership only.
use super::*;

pub(super) async fn resolve(
    db: &mut sqlx::SqliteConnection,
    tracks: &mut [Value],
    rules: &Rules,
) -> anyhow::Result<()> {
    let overrides = sqlx::query_as::<_, (String, Option<String>, Option<String>)>(
        "SELECT file_id,performers,composers FROM track_participants",
    )
    .fetch_all(&mut *db)
    .await?;
    let overrides: HashMap<_, _> = overrides
        .into_iter()
        .map(|(id, p, c)| (id, (p, c)))
        .collect();
    let mut bands = Rules::new();
    for (id, raw) in
        sqlx::query_as::<_, (String, String)>("SELECT artist_key,names FROM group_members")
            .fetch_all(&mut *db)
            .await?
    {
        bands.insert(id, serde_json::from_str(&raw)?);
    }
    for t in tracks.iter_mut() {
        if let Some((performers, composers)) = overrides.get(field(t, "id")) {
            if let Some(raw) = performers {
                t["performerOverride"] = serde_json::from_str(raw)?;
            }
            if let Some(raw) = composers {
                t["composerOverride"] = serde_json::from_str(raw)?;
            }
        }
    }
    index(tracks, rules);
    for t in tracks {
        let mut list = t["artists"].as_array().unwrap().clone();
        for artist in t["artists"].as_array().unwrap() {
            let group = field(artist, "key");
            if let Some(names) = bands.get(group) {
                for name in names {
                    list.push(json!({"name":name,"key":format!("name:{}",key(name)),"role":"member","via":group}));
                }
            }
        }
        let composers = t["composerOverride"]
            .as_array()
            .or_else(|| t["tagComposers"].as_array());
        let mut seen = HashSet::new();
        for name in composers.into_iter().flatten().filter_map(Value::as_str) {
            let id = key(name);
            if !id.is_empty() && seen.insert(id.clone()) {
                list.push(json!({"name":name,"key":format!("name:{id}"),"role":"composer"}));
            }
        }
        t["participants"] = Value::Array(list);
    }
    Ok(())
}

#[derive(serde::Deserialize, serde::Serialize)]
#[serde(deny_unknown_fields)]
struct Performer {
    name: String,
    role: String,
}

#[derive(serde::Deserialize)]
#[serde(tag = "kind", rename_all = "lowercase", deny_unknown_fields)]
enum Edit {
    Track {
        performers: Option<Vec<Performer>>,
        composers: Option<Vec<String>>,
    },
    Group {
        artist: String,
        names: Vec<String>,
    },
}

#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Change {
    id: String,
    version: i64,
    edit: Edit,
}

fn valid<'a>(names: impl Iterator<Item = &'a str>) -> bool {
    let mut seen = HashSet::new();
    for name in names {
        if name.trim() != name
            || name.is_empty()
            || name.len() > 1024
            || name.chars().any(char::is_control)
            || !seen.insert(key(name))
            || seen.len() > 64
        {
            return false;
        }
    }
    true
}

pub async fn save(State(s): State<App>, Json(input): Json<Change>) -> Result<Response> {
    Ok(write(&s.db, input).await?)
}

async fn write(db: &SqlitePool, input: Change) -> anyhow::Result<Response> {
    let mut tx = db.begin_with("BEGIN IMMEDIATE").await?;
    let current:bool=sqlx::query_scalar("SELECT version=? AND EXISTS(SELECT 1 FROM files WHERE id=? AND available=1) FROM recording_state")
        .bind(input.version).bind(&input.id).fetch_one(&mut *tx).await?;
    if !current {
        return Ok((
            StatusCode::CONFLICT,
            "Библиотека изменилась. Откройте участников заново.",
        )
            .into_response());
    }
    match input.edit {
        Edit::Track {
            performers,
            composers,
        } => {
            if performers.as_ref().is_some_and(|p| {
                !valid(p.iter().map(|a| a.name.as_str()))
                    || !p.iter().any(|a| a.role == "main")
                    || p.iter()
                        .any(|a| !matches!(a.role.as_str(), "main" | "featured"))
            }) || composers
                .as_ref()
                .is_some_and(|c| !valid(c.iter().map(String::as_str)))
            {
                return Ok((
                    StatusCode::BAD_REQUEST,
                    "Проверьте имена и роли. Нужен хотя бы один основной исполнитель.",
                )
                    .into_response());
            }
            if performers.is_none() && composers.is_none() {
                sqlx::query("DELETE FROM track_participants WHERE file_id=?")
                    .bind(&input.id)
                    .execute(&mut *tx)
                    .await?;
            } else {
                sqlx::query("INSERT OR REPLACE INTO track_participants VALUES(?,?,?)")
                    .bind(&input.id)
                    .bind(performers.map(|v| json!(v).to_string()))
                    .bind(composers.map(|v| json!(v).to_string()))
                    .execute(&mut *tx)
                    .await?;
            }
        }
        Edit::Group { artist, names } => {
            if !valid(names.iter().map(String::as_str)) {
                return Ok((StatusCode::BAD_REQUEST, "Укажите до 64 разных имён.").into_response());
            }
            // Resolve the same collection-wide rules and provider aliases as the reader.
            let tracks = super::collection(&mut tx).await?;
            let group = tracks
                .iter()
                .find(|t| t["id"] == input.id)
                .and_then(|t| t["artists"].as_array())
                .and_then(|list| list.iter().find(|a| a["key"] == artist));
            if group.is_none_or(|a| names.iter().any(|n| key(n) == key(field(a, "name")))) {
                return Ok((
                    StatusCode::BAD_REQUEST,
                    "Выберите исполнителя трека. Группа не может входить в собственный состав.",
                )
                    .into_response());
            }
            if names.is_empty() {
                sqlx::query("DELETE FROM group_members WHERE artist_key=?")
                    .bind(artist)
                    .execute(&mut *tx)
                    .await?;
            } else {
                sqlx::query("INSERT OR REPLACE INTO group_members VALUES(?,?)")
                    .bind(artist)
                    .bind(json!(names).to_string())
                    .execute(&mut *tx)
                    .await?;
            }
        }
    }
    catalog::credits_changed(&mut tx).await?;
    tx.commit().await?;
    Ok(StatusCode::NO_CONTENT.into_response())
}

#[cfg(test)]
mod tests {
    use super::*;
    async fn fixtures() -> anyhow::Result<SqlitePool> {
        let db = SqlitePool::connect("sqlite::memory:").await?;
        catalog::init(&db).await?;
        for (id, provider) in [
            ("single", "itunes:1"),
            ("album", "itunes:1"),
            ("other", "itunes:2"),
        ] {
            let tags = json!({"artist":"Group","artistIds":provider,"tagComposers":["Base"],"title":"Title"});
            sqlx::query("INSERT INTO files(id,path,stamp,tags) VALUES(?,?,'stamp',?)")
                .bind(id)
                .bind(id)
                .bind(tags.to_string())
                .execute(&db)
                .await?;
        }
        Ok(db)
    }
    async fn tracks(db: &SqlitePool) -> anyhow::Result<Vec<Value>> {
        let mut tx = db.begin().await?;
        let rows = sqlx::query_scalar::<_, String>(
            "SELECT json_set(metadata,'$.id',id) FROM catalog_files ORDER BY id",
        )
        .fetch_all(&mut *tx)
        .await?;
        let mut tracks: Vec<Value> = rows
            .iter()
            .map(|r| serde_json::from_str(r))
            .collect::<serde_json::Result<_>>()?;
        super::super::resolve(&mut tx, &mut tracks).await?;
        tx.commit().await?;
        Ok(tracks)
    }
    async fn edit(db: &SqlitePool, version: i64, edit: Value) -> anyhow::Result<u16> {
        Ok(write(
            db,
            Change {
                id: "single".into(),
                version,
                edit: serde_json::from_value(edit)?,
            },
        )
        .await?
        .status()
        .as_u16())
    }
    #[tokio::test]
    async fn group_identity_and_track_overrides_survive_new_tags() -> anyhow::Result<()> {
        let db = fixtures().await?;
        let v: i64 = sqlx::query_scalar("SELECT version FROM recording_state")
            .fetch_one(&db)
            .await?;
        sqlx::query("UPDATE files SET tags=json_set(tags,'$.energy',0.5) WHERE id='single'")
            .execute(&db)
            .await?;
        sqlx::query("UPDATE catalog_state SET version=version+1")
            .execute(&db)
            .await?;
        let group = json!({"kind":"group","artist":"id:itunes:1","names":["Member"]});
        assert_eq!(edit(&db, v, group.clone()).await?, 204);
        let change = json!({"kind":"track","performers":[{"name":"Group","role":"main"},{"name":"Guest","role":"featured"}],"composers":[]});
        assert_eq!(edit(&db, v, change.clone()).await?, 409);
        assert_eq!(edit(&db, v + 1, change).await?, 204);
        sqlx::query("UPDATE files SET tags=json_set(tags,'$.tagComposers',json_array('New')) WHERE id='single'").execute(&db).await?;
        let snapshot = tracks(&db).await?;
        let [album, other, single] = snapshot.as_slice() else {
            panic!()
        };
        assert_eq!(single["artists"][0]["key"], "id:itunes:1");
        assert_eq!(single["artists"][1]["role"], "featured");
        assert_eq!(single["participants"].as_array().unwrap().len(), 3);
        assert_eq!(single["participants"][2]["via"], "id:itunes:1");
        assert_eq!(album["participants"][1]["name"], "Member");
        assert_eq!(other["participants"][1]["name"], "Base");
        assert_eq!(other["participants"].as_array().unwrap().len(), 2);
        assert_eq!(
            edit(
                &db,
                v + 3,
                json!({"kind":"track","performers":null,"composers":null})
            )
            .await?,
            204
        );
        let single = &tracks(&db).await?[2];
        assert_eq!(single["artists"].as_array().unwrap().len(), 1);
        assert_eq!(single["participants"][2]["name"], "New");
        assert_eq!(
            edit(
                &db,
                v + 4,
                json!({"kind":"group","artist":"id:itunes:1","names":[]})
            )
            .await?,
            204
        );
        assert_eq!(
            tracks(&db).await?[0]["participants"]
                .as_array()
                .unwrap()
                .len(),
            2
        );
        Ok(())
    }
    #[tokio::test]
    async fn invalid_group_or_performer_does_not_change_catalog() -> anyhow::Result<()> {
        let db = fixtures().await?;
        let v: i64 = sqlx::query_scalar("SELECT version FROM recording_state")
            .fetch_one(&db)
            .await?;
        for bad in [
            json!({"kind":"group","artist":"id:itunes:2","names":["New"]}),
            json!({"kind":"group","artist":"id:itunes:1","names":["group"]}),
            json!({"kind":"track","performers":[{"name":"A","role":"featured"}]}),
            json!({"kind":"track","performers":[{"name":"A","role":"main"},{"name":"a","role":"featured"}]}),
            json!({"kind":"track","composers":["A","a"]}),
        ] {
            assert_eq!(edit(&db, v, bad).await?, 400);
        }
        Ok(())
    }
}
