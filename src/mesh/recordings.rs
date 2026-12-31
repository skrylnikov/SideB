//! Private Core v2 reader. The child sees an immutable stream of projected
//! metadata. SideB alone maps snapshot offsets back to playback IDs.
use super::*;
use tokio::process::{Child, ChildStdin, ChildStdout};

type Generation = (i64, i64, i64);

pub(super) struct Reader {
    version: Generation,
    ids: Vec<String>,
    people: BTreeMap<String, usize>,
    matches: Vec<(String, String, bool)>,
    child: Child,
    input: ChildStdin,
    output: BufReader<ChildStdout>,
}

fn program() -> PathBuf {
    setting("SIDEB_SIFTMESH_LIBRARY_BIN").unwrap_or_else(|| {
        let local = PathBuf::from("../SiftMesh/target/release/siftmesh-library");
        if local.is_file() {
            local
        } else {
            "siftmesh-library".into()
        }
    })
}

pub(super) fn installed() -> bool {
    available(&program())
}

#[derive(Deserialize, serde::Serialize)]
#[serde(deny_unknown_fields)]
pub struct Search {
    q: String,
    #[serde(default)]
    offset: usize,
    #[serde(default)]
    multiple: bool,
    #[serde(default)]
    collaboration: bool,
    participant: Option<String>,
    role: Option<String>,
}

// The row order must be identical for both the JSON stream and the ID map.
// Do not use the path, the raw tags or a stale fingerprint in the projection.
const SNAPSHOT: &str = r#"
WITH tracks AS (
 SELECT id, stamp, metadata AS m,
   CASE WHEN trim(coalesce(metadata->>'album',''))<>'' OR rid IS NOT NULL THEN edition END AS edition,
   max(0,coalesce(CAST(metadata->>'disc' AS INTEGER),0)) AS disc,
   max(0,coalesce(CAST(metadata->>'track' AS INTEGER),0)) AS track
 FROM library_editions
)
SELECT f.id,f.m,json_object(
 'title', f.m->>'title', 'artist', f.m->>'artist', 'album', f.m->>'album',
 'recording',nullif(f.m->>'recording',''),
 'duration_ms', max(0,cast(round(coalesce(f.m->>'duration',0)*1000) AS INTEGER)),
 'frames',json(coalesce(p.frames,'[]')),
 'slot',json(CASE WHEN f.edition IS NOT NULL THEN json_array(
   dense_rank() OVER (ORDER BY f.edition),
   row_number() OVER (PARTITION BY f.edition ORDER BY f.disc,f.track,f.m->>'title',f.id),
   f.disc,f.track) END))
FROM tracks f LEFT JOIN mesh_prints p ON p.file_id=f.id AND p.stamp=f.stamp
ORDER BY f.id"#;

async fn generation(
    db: impl sqlx::Executor<'_, Database = sqlx::Sqlite>,
) -> anyhow::Result<Generation> {
    Ok(sqlx::query_as("SELECT (SELECT version FROM recording_state),count(*),coalesce(max(rowid),0) FROM mesh_prints")
       .fetch_one(db).await?)
}

impl Reader {
    async fn start(db: &SqlitePool, bin: &Path) -> anyhow::Result<Self> {
        let mut tx = db.begin().await?;
        let version = generation(&mut *tx).await?;
        let source = sqlx::query_as::<_, (String, String, String)>(SNAPSHOT)
            .fetch_all(&mut *tx)
            .await?;
        let mut tracks = Vec::with_capacity(source.len());
        let mut rows = Vec::with_capacity(source.len());
        for (id, raw, line) in source {
            let mut track: Value = serde_json::from_str(&raw)?;
            track["id"] = json!(id);
            tracks.push(track);
            rows.push((id, line));
        }
        artists::resolve(&mut tx, &mut tracks).await?;
        let matches = sqlx::query_as::<_,(String,String,bool)>(
            "SELECT a,b,equivalent FROM recording_matches JOIN files x ON x.id=a JOIN files y ON y.id=b WHERE x.available=1 AND y.available=1 AND NOT EXISTS(SELECT 1 FROM copy_links WHERE file_id IN (a,b) AND leader<>file_id) ORDER BY a,b")
            .fetch_all(&mut *tx).await?;
        tx.commit().await?;
        let mut header = json!({"rows":rows.len()});
        if !matches.is_empty() {
            let positions = rows
                .iter()
                .enumerate()
                .map(|(i, (id, _))| (id, i))
                .collect::<BTreeMap<_, _>>();
            header["matches"] = json!(
                matches
                    .iter()
                    .map(|(a, b, same)| (positions[a], positions[b], same))
                    .collect::<Vec<_>>()
            );
        }
        let mut child = command(bin).stdin(Stdio::piped()).spawn()?;
        let mut input = child.stdin.take().context("missing input")?;
        let output = BufReader::new(child.stdout.take().context("missing output")?);
        input.write_all(format!("{header}\n").as_bytes()).await?;
        let mut ids = Vec::with_capacity(rows.len());
        let mut people = BTreeMap::new();
        for ((id, line), track) in rows.into_iter().zip(tracks) {
            let mut projected: Value = serde_json::from_str(&line)?;
            let mut credits = vec![];
            for credit in track["participants"]
                .as_array()
                .context("missing credits")?
            {
                let key = credit["key"].as_str().context("missing artist key")?;
                let ordinal = people.len();
                let person = *people.entry(key.to_owned()).or_insert(ordinal);
                credits.push(json!({"person":person,"name":credit["name"],"role":credit["role"]}));
            }
            projected["credits"] = Value::Array(credits);
            let line = projected.to_string();
            ids.push(id);
            input.write_all(line.as_bytes()).await?;
            input.write_all(b"\n").await?;
        }
        Ok(Self {
            version,
            ids,
            people,
            matches,
            child,
            input,
            output,
        })
    }

    async fn search(&mut self, query: &Search) -> anyhow::Result<Value> {
        let mut request = serde_json::to_value(query)?;
        if let Some(key) = &query.participant {
            request["participant"] =
                json!(self.people.get(key).copied().unwrap_or(self.people.len()));
        }
        self.input.write_all(&serde_json::to_vec(&request)?).await?;
        self.input.write_all(b"\n").await?;
        self.input.flush().await?;
        let mut line = String::new();
        ensure!(
            self.output.read_line(&mut line).await? > 0,
            "reader stopped"
        );
        let mut result: Value = serde_json::from_str(&line)?;
        ensure!(
            result["files"].as_u64() == Some(self.ids.len() as u64),
            "snapshot mismatch"
        );
        for group in result["groups"].as_array_mut().context("missing groups")? {
            let entries = group.as_array_mut().context("invalid group")?;
            ensure!(!entries.is_empty());
            for item in entries {
                let idx = item.as_u64().context("invalid offset")?;
                *item = json!(self.ids.get(usize::try_from(idx)?).context("unknown row")?);
            }
        }
        result["matches"] = json!(self.matches);
        result["version"] = json!(self.version.0);
        Ok(result)
    }
}

async fn lookup(s: &Server, query: &Search) -> anyhow::Result<Value> {
    let mut slot = s.mesh.recordings.lock().await;
    let version = generation(&s.db).await?;
    // Take ownership until a complete reply arrives. Timeout, cancellation or a
    // broken pipe drops the process, so a late answer cannot serve another query.
    let mut reader = match slot.take() {
        Some(mut entry) if entry.version == version => {
            if entry.child.try_wait()?.is_none() {
                entry
            } else {
                Reader::start(&s.db, &program()).await?
            }
        }
        _ => Reader::start(&s.db, &program()).await?,
    };
    let result = reader.search(query).await?;
    *slot = Some(reader);
    Ok(result)
}

pub async fn search(State(s): State<App>, Json(input): Json<Search>) -> Result<Response> {
    if input
        .role
        .as_deref()
        .is_some_and(|r| !matches!(r, "main" | "featured" | "composer" | "member"))
        || input
            .participant
            .as_ref()
            .is_some_and(|k| k.is_empty() || k.len() > 8192)
    {
        return Ok((StatusCode::BAD_REQUEST, "Проверьте имя и роль участника.").into_response());
    }
    if input.q.len() > 512 {
        return Ok((StatusCode::BAD_REQUEST, "Сократите запрос до 512 байт.").into_response());
    }
    if !installed() {
        return Ok((
            StatusCode::SERVICE_UNAVAILABLE,
            "Для поиска по записям нужен siftmesh-library на сервере SideB.",
        )
            .into_response());
    }
    match timeout(Duration::from_secs(60), lookup(&s, &input)).await {
        Ok(result) => Ok(Json(result?).into_response()),
        Err(_) => Ok((
            StatusCode::GATEWAY_TIMEOUT,
            "Не удалось подготовить каталог за минуту. Повторите запрос.",
        )
            .into_response()),
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "lowercase")]
enum Choice {
    Same,
    Different,
    Auto,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Decision {
    left: String,
    right: String,
    version: i64,
    choice: Choice,
}

pub async fn decide(State(s): State<App>, Json(input): Json<Decision>) -> Result<Response> {
    Ok(save_decision(&s.db, input).await?)
}

async fn save_decision(db: &SqlitePool, input: Decision) -> anyhow::Result<Response> {
    let mut pair = [input.left, input.right];
    pair.sort();
    let [a, b] = pair;
    if a == b {
        return Ok((StatusCode::BAD_REQUEST, "Выберите два разных файла.").into_response());
    }
    let mut tx = db.begin_with("BEGIN IMMEDIATE").await?;
    let valid:bool=sqlx::query_scalar("SELECT version=? AND (SELECT count(*) FROM files WHERE id IN (?,?) AND available=1)=2 FROM recording_state")
        .bind(input.version).bind(&a).bind(&b).fetch_one(&mut *tx).await?;
    if !valid {
        return Ok((
            StatusCode::CONFLICT,
            "Библиотека изменилась. Обновите записи и повторите выбор.",
        )
            .into_response());
    }
    let query=match input.choice {
        Choice::Auto=>sqlx::query("DELETE FROM recording_matches WHERE a=? AND b=?").bind(&a).bind(&b),
        choice=>sqlx::query("INSERT INTO recording_matches VALUES(?,?,?) ON CONFLICT(a,b) DO UPDATE SET equivalent=excluded.equivalent WHERE equivalent<>excluded.equivalent")
            .bind(&a).bind(&b).bind(matches!(choice,Choice::Same)),
    };
    if query.execute(&mut *tx).await?.rows_affected() > 0 {
        // Any newly introduced contradiction touches the component of a.
        let conflict:bool=sqlx::query_scalar("WITH RECURSIVE linked(id) AS (
          SELECT ? UNION SELECT CASE WHEN a=id THEN b ELSE a END FROM linked
          JOIN recording_matches ON (a=id OR b=id) AND equivalent=1
        ) SELECT EXISTS(SELECT 1 FROM recording_matches WHERE equivalent=0 AND a IN linked AND b IN linked)")
            .bind(&a).fetch_one(&mut *tx).await?;
        if conflict {
            return Ok((StatusCode::CONFLICT,"Это противоречит другому ручному решению. Сначала верните его в автоматический режим.").into_response());
        }
        catalog::credits_changed(&mut tx).await?;
    }
    tx.commit().await?;
    Ok(StatusCode::NO_CONTENT.into_response())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[tokio::test]
    async fn canonical_pairs_stale_changes_and_cycles() -> anyhow::Result<()> {
        let db = SqlitePool::connect("sqlite::memory:").await?;
        catalog::init(&db).await?;
        sqlx::query("INSERT INTO files(id,path,stamp,tags) VALUES('a','1','x','{}'),('b','2','x','{}'),('c','3','x','{}')").execute(&db).await?;
        let save = |a: &str, b: &str, choice, version| {
            save_decision(
                &db,
                Decision {
                    left: a.into(),
                    right: b.into(),
                    choice,
                    version,
                },
            )
        };
        let v = generation(&db).await?.0;
        assert_eq!(save("b", "a", Choice::Same, v).await?.status(), 204);
        assert_eq!(save("b", "c", Choice::Same, v).await?.status(), 409);
        assert_eq!(save("b", "c", Choice::Same, v + 1).await?.status(), 204);
        assert_eq!(
            save("a", "c", Choice::Different, v + 2).await?.status(),
            409
        );
        assert_eq!(save("a", "b", Choice::Auto, v + 2).await?.status(), 204);
        assert_eq!(
            save("a", "c", Choice::Different, v + 3).await?.status(),
            204
        );
        assert_eq!(save("a", "b", Choice::Same, v + 4).await?.status(), 409);
        assert_eq!(save("a", "a", Choice::Same, v + 4).await?.status(), 400);
        assert_eq!(save("a", "d", Choice::Same, v + 4).await?.status(), 409);
        assert_eq!(generation(&db).await?.0, v + 4);
        Ok(())
    }
}
