//! Optional sharing of file storage between completed, unpublished downloads.
use super::*;
use anyhow::ensure;
use std::{fs, os::unix::fs::MetadataExt};

#[derive(serde::Deserialize)]
pub struct Compact {
    cluster: String,
    confirmed: bool,
}
struct File {
    id: String,
    path: PathBuf,
    stamp: String,
}
impl File {
    fn check(&self) -> anyhow::Result<fs::Metadata> {
        ensure!(self.path.canonicalize()? == self.path);
        let m = self.path.symlink_metadata()?;
        ensure!(m.is_file() && m.nlink() == 1 && catalog::file_stamp(&m)? == self.stamp);
        Ok(m)
    }
}
fn identical(a: &File, b: &File) -> anyhow::Result<bool> {
    let x = a.check()?;
    let y = b.check()?;
    if (x.dev(), x.uid(), x.gid(), x.mode(), x.len())
        != (y.dev(), y.uid(), y.gid(), y.mode(), y.len())
    {
        return Ok(false);
    }
    let mut left = fs::File::open(&a.path)?;
    let mut right = fs::File::open(&b.path)?;
    let mut l = [0u8; 65536];
    let mut r = [0u8; 65536];
    loop {
        let n = left.read(&mut l)?;
        if n == 0 {
            return Ok(right.read(&mut r)? == 0);
        }
        right.read_exact(&mut r[..n])?;
        if l[..n] != r[..n] {
            return Ok(false);
        }
    }
}

pub async fn compact(State(s): State<App>, Json(data): Json<Compact>) -> Result<Response> {
    if !data.confirmed {
        return Ok(StatusCode::FORBIDDEN.into_response());
    }
    let root = s.downloads.canonicalize()?;
    let rows = sqlx::query_as::<_, (i64, String, String, String)>(
        "SELECT slot,file_id,path,m.stamp FROM copy_links m JOIN files f ON f.id=m.file_id
         WHERE cluster=? AND merged=1 AND exact=1 AND m.available=1 ORDER BY slot,priority",
    )
    .bind(&data.cluster)
    .fetch_all(&s.db)
    .await?;
    let mut previous = None;
    let mut bytes = 0;
    for (slot, id, path, stamp) in rows {
        let path = PathBuf::from(path);
        let Some(job) = path
            .strip_prefix(&root)
            .ok()
            .and_then(|v| v.iter().next())
            .and_then(|v| v.to_str())
        else {
            continue;
        };
        if job.len() != 40
            || !job.bytes().all(|b| b.is_ascii_hexdigit())
            || s.music.iter().any(|r| path.starts_with(r))
        {
            continue;
        }
        if !sqlx::query_scalar::<_, bool>(
            "SELECT EXISTS(SELECT 1 FROM jobs WHERE id=? AND status='done')",
        )
        .bind(job)
        .fetch_one(&s.db)
        .await?
        {
            continue;
        }
        let b = File { id, path, stamp };
        let Some((_, a)) = previous.take().filter(|(i, _)| *i == slot) else {
            previous = Some((slot, b));
            continue;
        };
        let Some((a, b)) = tokio::task::spawn_blocking(move || {
            identical(&a, &b).unwrap_or(false).then_some((a, b))
        })
        .await?
        else {
            continue;
        };
        // Check membership again after the slow comparison, without locking the DB during I/O.
        let mut tx = s.db.begin_with("BEGIN IMMEDIATE").await?;
        let valid=sqlx::query_scalar::<_,bool>(
            "SELECT count(*)=2 FROM copy_links m JOIN files f ON f.id=m.file_id
             WHERE cluster=? AND merged AND exact AND m.available AND
             ((file_id=? AND m.stamp=? AND path=?) OR (file_id=? AND m.stamp=? AND path=?))
             AND NOT EXISTS(SELECT 1 FROM album_seeds,json_each(members) WHERE value->>0=m.file_id)")
            .bind(&data.cluster).bind(&a.id).bind(&a.stamp).bind(a.path.to_str())
            .bind(&b.id).bind(&b.stamp).bind(b.path.to_str()).fetch_one(&mut *tx).await?;
        if !valid {
            continue;
        }
        let tmp = tempfile::tempdir_in(b.path.parent().unwrap())?;
        let link = tmp.path().join("copy");
        a.check()?;
        let m = b.check()?;
        fs::hard_link(&a.path, &link)?;
        if catalog::file_stamp(&link.metadata()?)? != a.stamp || b.check()?.ino() != m.ino() {
            continue;
        }
        fs::rename(link, &b.path)?;
        sqlx::query("UPDATE copy_members SET stamp=? WHERE file_id=?")
            .bind(&a.stamp)
            .bind(&b.id)
            .execute(&mut *tx)
            .await?;
        sqlx::query("UPDATE files SET stamp=? WHERE id=?")
            .bind(&a.stamp)
            .bind(&b.id)
            .execute(&mut *tx)
            .await?;
        tx.commit().await?;
        bytes += m.len();
    }
    Ok(Json(json!({"bytes":bytes})).into_response())
}
