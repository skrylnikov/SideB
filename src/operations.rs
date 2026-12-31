use super::*;
use std::time::Duration;

pub async fn issue(db: &SqlitePool, task: &str, item: &str, message: &str) -> anyhow::Result<()> {
    sqlx::query("INSERT OR REPLACE INTO operation_errors VALUES(?,?,?)")
        .bind(task)
        .bind(item)
        .bind(message)
        .execute(db)
        .await?;
    Ok(())
}
pub async fn report(db: &SqlitePool, task: &str, error: Option<anyhow::Error>) {
    let result = if let Some(e) = error {
        eprintln!("{task}: {e:#}");
        issue(db, task, "", &e.to_string()).await
    } else {
        sqlx::query("DELETE FROM operation_errors WHERE task=? AND item=''")
            .bind(task)
            .execute(db)
            .await
            .map(|_| ())
            .map_err(Into::into)
    };
    if let Err(e) = result {
        eprintln!("Operations: {e}")
    }
}

pub async fn scheduler(s: App) {
    let mut previous = None;
    loop {
        while *s.scan.lock().await == "running" {
            tokio::time::sleep(Duration::from_secs(2)).await
        }
        let signature=sqlx::query_scalar::<_,String>("SELECT coalesce(group_concat(id||stamp||json_extract(metadata,'$.revision') ORDER BY id),'') FROM catalog_files").fetch_one(&s.db).await;
        match signature {
            Ok(key) => {
                if mesh::automatic(&s, previous.as_ref() != Some(&key)).await {
                    previous = Some(key)
                }
                report(&s.db, "Планировщик", None).await;
            }
            Err(e) => report(&s.db, "Планировщик", Some(e.into())).await,
        }
        tokio::time::sleep(Duration::from_secs(900)).await;
        scan(State(s.clone())).await;
    }
}

pub async fn reset(State(s): State<App>, AxPath(task): AxPath<String>) -> Result<StatusCode> {
    let sql = match task.as_str() {
        "colors" => "DELETE FROM cover_colors",
        "audio" => {
            "UPDATE files SET tags=json_remove(tags,'$.energy') WHERE available=1 AND json_type(tags,'$.energy')='null'"
        }
        _ => return Ok(StatusCode::NOT_FOUND),
    };
    let mut tx = s.db.begin().await?;
    sqlx::query(sql).execute(&mut *tx).await?;
    sqlx::query("UPDATE catalog_state SET version=version+1")
        .execute(&mut *tx)
        .await?;
    tx.commit().await?;
    Ok(StatusCode::ACCEPTED)
}
pub async fn status(State(s): State<App>) -> Result<Json<Value>> {
    let counts=sqlx::query_as::<_,(String,i64)>("
        SELECT coalesce(c.state,'pending'),count(*) FROM files f LEFT JOIN cover_colors c ON c.file_id=f.id AND c.stamp=f.stamp WHERE available=1 GROUP BY 1
        UNION ALL SELECT coalesce(json_type(tags,'$.energy'),'waiting'),count(*) FROM files WHERE available=1 GROUP BY 1
        UNION ALL SELECT 'job_'||status,count(*) FROM jobs GROUP BY 1
        UNION ALL SELECT 'album_'||status,count(*) FROM album_checks WHERE album_key IN (SELECT album_key FROM album_files) GROUP BY 1")
        .fetch_all(&s.db).await?;
    let problems=sqlx::query_as::<_,(String,String,String)>("
        SELECT e.task, CASE WHEN e.task='Публикация' THEN
          coalesce(nullif(f.metadata->>'albumArtist',''),nullif(f.metadata->>'artist',''),'Неизвестный исполнитель')
          ||' — '||coalesce(nullif(f.metadata->>'album',''),nullif(f.metadata->>'title',''),'Без названия')
          ELSE e.item END,
          CASE WHEN e.task='Публикация' AND e.message LIKE 'opening /data/albums/pins/%'
               THEN 'В прошлый раз не удалось открыть файл раздачи. Ожидается повторная попытка.'
               WHEN e.task='Публикация' AND e.message='original too large'
               THEN 'Предыдущая попытка превысила старый лимит размера. Ожидается повторная попытка.'
               ELSE e.message END
        FROM operation_errors e LEFT JOIN catalog_files f ON e.task='Публикация' AND f.id=e.item
        WHERE e.task!='Загрузка' OR e.item IN (SELECT id FROM jobs WHERE status='failed')
        UNION ALL SELECT 'Цвет обложек',path,error FROM files f JOIN cover_colors c ON c.file_id=f.id AND c.stamp=f.stamp WHERE available=1 AND c.state='error'
        UNION ALL SELECT 'Анализ звука',path,coalesce(json_extract(tags,'$.audioError'),'Нет оценки. Проверьте доступ к файлу и FFmpeg') FROM files WHERE available=1 AND json_type(tags,'$.energy')='null'
        UNION ALL SELECT 'Загрузка',coalesce(nullif(name,''),id),'Ошибка передачи или импорта' FROM jobs WHERE status='failed' AND id NOT IN (SELECT item FROM operation_errors WHERE task='Загрузка')
        UNION ALL SELECT 'Метаданные',provider,'Источник временно недоступен. Повтор через несколько минут' FROM metadata_backoff WHERE retry_after>unixepoch()
        UNION ALL SELECT 'Метаданные',json_extract(album_key,'$[1]')||' — '||json_extract(album_key,'$[0]'),'Не удалось проверить альбом. Запланирован повтор' FROM album_checks WHERE status IN ('retry','review_retry') AND album_key IN (SELECT album_key FROM album_files)
        ORDER BY 1,2").fetch_all(&s.db).await?;
    let enabled: bool = sqlx::query_scalar("SELECT enabled FROM enrichment")
        .fetch_one(&s.db)
        .await?;
    Ok(Json(
        json!({"counts":counts.into_iter().collect::<std::collections::BTreeMap<_,_>>(),"issues":problems,"scan":*s.scan.lock().await,"enabled":enabled,"mesh":mesh::summary(&s).await}),
    ))
}
