PRAGMA journal_mode=WAL;
CREATE TABLE IF NOT EXISTS files (
 id TEXT PRIMARY KEY, path TEXT UNIQUE NOT NULL, stamp TEXT NOT NULL,
 tags TEXT NOT NULL, available INTEGER NOT NULL DEFAULT 1
);
CREATE TABLE IF NOT EXISTS revisions (
 seq INTEGER PRIMARY KEY, file_id TEXT NOT NULL REFERENCES files(id),
 provider TEXT NOT NULL, external_id TEXT, fields TEXT NOT NULL,
 author TEXT NOT NULL DEFAULT 'owner', created INTEGER DEFAULT (unixepoch())
);
CREATE INDEX IF NOT EXISTS revisions_file ON revisions(file_id,seq);
CREATE TABLE IF NOT EXISTS jobs (
 id TEXT PRIMARY KEY, source TEXT UNIQUE NOT NULL, status TEXT NOT NULL,
 progress INTEGER DEFAULT 0, name TEXT DEFAULT '', created INTEGER DEFAULT (unixepoch()),
 format TEXT NOT NULL DEFAULT '', quality TEXT NOT NULL DEFAULT ''
);

CREATE TABLE IF NOT EXISTS job_resume (
 id TEXT PRIMARY KEY REFERENCES jobs(id) ON DELETE CASCADE,
 metainfo BLOB, attempt INTEGER NOT NULL DEFAULT 1,
 retry_at INTEGER NOT NULL DEFAULT 0, deadline INTEGER NOT NULL DEFAULT (unixepoch()+86400)
);
CREATE TRIGGER IF NOT EXISTS job_resume_cleanup AFTER UPDATE OF status ON jobs
WHEN NEW.status IN ('done','skipped')
BEGIN DELETE FROM job_resume WHERE id=NEW.id; END;
CREATE TRIGGER IF NOT EXISTS job_manual_resume AFTER UPDATE OF status ON jobs
WHEN NEW.status='queued' AND OLD.status IN ('paused','failed')
BEGIN UPDATE job_resume SET attempt=1,retry_at=0,deadline=unixepoch()+86400 WHERE id=NEW.id; END;

CREATE TABLE IF NOT EXISTS catalog_state (
 id INTEGER PRIMARY KEY CHECK(id=1), version INTEGER NOT NULL
);
INSERT OR IGNORE INTO catalog_state VALUES(1,0);
CREATE TRIGGER IF NOT EXISTS created_file AFTER INSERT ON files
BEGIN UPDATE catalog_state SET version=version+1; END;
CREATE TRIGGER IF NOT EXISTS changed_file AFTER UPDATE ON files
BEGIN UPDATE catalog_state SET version=version+1; END;
CREATE TRIGGER IF NOT EXISTS updated_metadata AFTER INSERT ON revisions
BEGIN UPDATE catalog_state SET version=version+1; END;

CREATE TABLE IF NOT EXISTS provider_cache (
 provider TEXT NOT NULL, query TEXT NOT NULL, response TEXT NOT NULL,
 created INTEGER DEFAULT (unixepoch()), PRIMARY KEY(provider,query)
);
CREATE TABLE IF NOT EXISTS tracker_settings (
 id INTEGER PRIMARY KEY CHECK(id=1),
 rutracker_cookie TEXT NOT NULL DEFAULT ''
);
INSERT OR IGNORE INTO tracker_settings(id) VALUES(1);
CREATE TABLE IF NOT EXISTS utp_settings (
 id INTEGER PRIMARY KEY CHECK(id=1),
 fast_start INTEGER NOT NULL DEFAULT 1,
 hybrid INTEGER NOT NULL DEFAULT 0
);
INSERT OR IGNORE INTO utp_settings(id,fast_start) VALUES(1,1);

CREATE TABLE IF NOT EXISTS listener (
 id INTEGER PRIMARY KEY CHECK(id=1), version INTEGER NOT NULL, state TEXT NOT NULL
);
INSERT OR IGNORE INTO listener VALUES(1,0,'{}');
CREATE TABLE IF NOT EXISTS listening_events (
 seq INTEGER PRIMARY KEY, event_id TEXT UNIQUE NOT NULL, kind TEXT NOT NULL,
 track TEXT, mode TEXT, seconds REAL, context TEXT, reward REAL, at_ms INTEGER, value INTEGER
);
CREATE INDEX IF NOT EXISTS listening_track ON listening_events(track,seq);

CREATE TABLE IF NOT EXISTS embeat_matches (
 file_id TEXT PRIMARY KEY REFERENCES files(id) ON DELETE CASCADE,
 stamp TEXT NOT NULL, revision INTEGER NOT NULL, patch TEXT NOT NULL
);
CREATE TABLE IF NOT EXISTS enrichment (
 id INTEGER PRIMARY KEY CHECK(id=1), enabled INTEGER NOT NULL DEFAULT 0,
 retry_after INTEGER NOT NULL DEFAULT 0
);
INSERT OR IGNORE INTO enrichment(id) VALUES(1);
-- Private lookup cache. Only artist_seeds can be published.
CREATE TABLE IF NOT EXISTS artist_profiles (
 id INTEGER PRIMARY KEY AUTOINCREMENT, artist TEXT UNIQUE NOT NULL,
 retry_after INTEGER NOT NULL, profile TEXT, photo BLOB, thumb BLOB
);
CREATE TABLE IF NOT EXISTS album_checks (
 album_key TEXT PRIMARY KEY, signature TEXT NOT NULL, status TEXT NOT NULL,
 checked INTEGER DEFAULT (unixepoch())
);
CREATE TABLE IF NOT EXISTS release_art (
 release TEXT PRIMARY KEY, jpeg BLOB, retry_after INTEGER NOT NULL
);
BEGIN;
DROP VIEW IF EXISTS album_editions;
DROP VIEW IF EXISTS album_files;
DROP VIEW IF EXISTS catalog_files;
CREATE VIEW catalog_files AS
SELECT f.id,f.path,f.stamp,f.tags,
 json_array(json_extract(f.tags,'$.album'), coalesce(f.tags->>'groupArtist',nullif(json_extract(f.tags,'$.albumArtist'),''),json_extract(f.tags,'$.artist'))) AS album_key,
 -- A confirmed value supersedes a path guess even when the strings match.
 json_set(json_patch(CASE WHEN r.seq IS NOT NULL AND f.tags->>'pathSources' IS NOT NULL
   THEN json_set(f.tags,'$.pathSources',(SELECT json_group_object(key,value)
     FROM json_each(f.tags,'$.pathSources') WHERE json_type(r.fields,'$.'||key) IS NULL))
   ELSE f.tags END,coalesce(r.fields,'{}')),'$.revision',coalesce(r.seq,0),'$.source',coalesce(r.provider,'file')) AS metadata
FROM files f LEFT JOIN revisions r ON r.seq=(SELECT max(seq) FROM revisions WHERE file_id=f.id)
WHERE f.available=1;

-- Without ALBUMARTIST, infer a compilation only inside one numbered folder.
-- Use a member ID to distinguish copies without exposing filesystem paths.
CREATE VIEW album_files AS
WITH candidates AS (
 SELECT id, tags->>'album' AS title, coalesce(tags->>'date','') AS year,
   substr(path,1,length(path)-length(json_extract(replace(json_array(path),'/','","'),'$[#-1]'))) AS folder,
   coalesce(tags->>'groupArtist',tags->>'artist') AS performer,
   cast(tags->>'track' AS INTEGER) AS number, coalesce(cast(tags->>'disc' AS INTEGER),0) AS disc
 FROM files WHERE available=1 AND instr(path,'/')>0 AND trim(tags->>'album')<>''
   AND coalesce(tags->>'albumArtist','')='' AND coalesce(tags->>'release','')=''
), compilations AS (
 SELECT title,year,folder,min(id) AS member FROM candidates
 GROUP BY title,year,folder HAVING count(DISTINCT performer)>1
   AND count(number)=count(*) AND min(number)>0 AND count(DISTINCT json_array(disc,number))=count(*)
)
SELECT f.id,f.path,f.stamp,f.tags,f.metadata,
 CASE WHEN member IS NULL THEN f.album_key ELSE json_array(title,'Разные исполнители',member) END AS album_key
FROM catalog_files f LEFT JOIN (candidates JOIN compilations USING(title,year,folder)) USING(id);

-- A previous lookup may have identified only the tracks without guests.
-- Attach a remaining guest track only when the release is unambiguous.
CREATE VIEW album_editions AS
WITH base AS (
 SELECT *,nullif(metadata->>'release','') AS rid,
   coalesce(nullif(metadata->>'albumArtist',''),metadata->>'artist') AS credit,
   coalesce(nullif(tags->>'albumArtist',''),tags->>'artist') AS original_credit
 FROM album_files
), grouped AS (
 SELECT *, CASE WHEN credit=original_credit THEN json_extract(album_key,'$[1]')
                ELSE credit END AS album_credit
 FROM base
), releases AS (
 SELECT album_key,min(rid) AS rid FROM grouped WHERE rid IS NOT NULL
 GROUP BY album_key HAVING count(DISTINCT rid)=1
)
SELECT g.*,CASE
 WHEN g.rid IS NOT NULL THEN 'release:'||g.rid
 WHEN trim(coalesce(metadata->>'album',''))='' THEN 'single:'||id
 WHEN r.rid IS NOT NULL AND album_credit<>credit AND metadata->>'album'=tags->>'album' THEN 'release:'||r.rid
 WHEN json_array_length(album_key)=3 AND credit=original_credit AND metadata->>'album'=tags->>'album' THEN album_key
 ELSE json_array(metadata->>'album',album_credit) END AS edition
FROM grouped g LEFT JOIN releases r USING(album_key);
COMMIT;
CREATE TABLE IF NOT EXISTS metadata_backoff(
 provider TEXT PRIMARY KEY, retry_after INTEGER NOT NULL
);

-- Local Chromaprint cache. The audio stamp, not a tag revision, invalidates a print.
CREATE TABLE IF NOT EXISTS mesh_prints (
 file_id TEXT PRIMARY KEY REFERENCES files(id) ON DELETE CASCADE,
 stamp TEXT NOT NULL, frames TEXT NOT NULL
);

-- Physical files and existing torrent approvals never change when copies are grouped.
CREATE TABLE IF NOT EXISTS copy_proofs (
 file_id TEXT PRIMARY KEY REFERENCES files(id) ON DELETE CASCADE,
 stamp TEXT NOT NULL, proof TEXT NOT NULL
);
CREATE TABLE IF NOT EXISTS copy_members (
 file_id TEXT PRIMARY KEY REFERENCES files(id) ON DELETE CASCADE,
 cluster TEXT NOT NULL, folder TEXT NOT NULL, slot INTEGER NOT NULL,
 priority INTEGER NOT NULL, edition TEXT NOT NULL, exact INTEGER NOT NULL,
 compatible INTEGER NOT NULL, stamp TEXT NOT NULL
);
CREATE INDEX IF NOT EXISTS copy_cluster ON copy_members(cluster);
CREATE TABLE IF NOT EXISTS copy_choices (
 cluster TEXT PRIMARY KEY, preferred TEXT
);
CREATE TRIGGER IF NOT EXISTS invalidate_copy AFTER UPDATE OF path,stamp ON files
WHEN OLD.path IS NOT NEW.path OR (OLD.stamp IS NOT NEW.stamp AND EXISTS(SELECT 1 FROM copy_members WHERE file_id=NEW.id AND stamp<>NEW.stamp))
BEGIN DELETE FROM copy_members WHERE cluster=(SELECT cluster FROM copy_members WHERE file_id=NEW.id); END;
CREATE TRIGGER IF NOT EXISTS revise_copy AFTER INSERT ON revisions
BEGIN DELETE FROM copy_members WHERE cluster=(SELECT cluster FROM copy_members WHERE file_id=NEW.file_id); END;
DROP VIEW IF EXISTS player_tracks;
DROP VIEW IF EXISTS library_editions;
DROP VIEW IF EXISTS copy_links;
CREATE VIEW copy_links AS
WITH choices AS (
 SELECT m.*,f.available,c.preferred,
   CASE WHEN c.cluster IS NULL THEN exact ELSE compatible AND c.preferred IS NOT NULL END AS merged
 FROM copy_members m JOIN files f ON f.id=m.file_id AND f.stamp=m.stamp
 LEFT JOIN copy_choices c USING(cluster)
)
SELECT *,CASE WHEN merged THEN first_value(file_id) OVER (
 PARTITION BY cluster,slot ORDER BY available DESC,folder IS preferred DESC,priority,file_id)
 ELSE file_id END AS leader,
 CASE WHEN merged THEN edition ELSE 'copy:'||folder END AS visible_edition
FROM choices;
CREATE VIEW library_editions AS
 SELECT f.id,f.path,f.stamp,f.tags,f.metadata,f.album_key,f.album_credit,f.rid,
 coalesce(c.visible_edition,f.edition) AS edition
 FROM album_editions f LEFT JOIN copy_links c ON c.file_id=f.id
 WHERE c.leader IS NULL OR c.leader=f.id;

-- Common playback metadata, independent of artwork, downloads and review cards.
CREATE VIEW player_tracks AS
 SELECT f.*,
 coalesce((SELECT json_patch(f.metadata,e.patch) FROM embeat_matches e
   WHERE e.file_id=f.id AND e.stamp=f.stamp AND e.revision=(f.metadata->>'revision')
   AND e.patch<>'{}'),f.metadata) AS playback,
 CASE WHEN f.metadata->>'source'='auto' OR EXISTS(
   SELECT 1 FROM revision_layers l WHERE l.seq=(f.metadata->>'revision')
   AND l.provider='auto' AND coalesce(f.metadata->>'release','')<>'')
 THEN json_array(f.album_key->>1,f.album_key->>0) END AS original_album
 FROM library_editions f;

CREATE TABLE IF NOT EXISTS cover_colors (
 file_id TEXT PRIMARY KEY REFERENCES files(id) ON DELETE CASCADE,
 stamp TEXT NOT NULL, source TEXT NOT NULL, state TEXT NOT NULL,
 hue INTEGER, error TEXT, checked INTEGER NOT NULL DEFAULT (unixepoch())
);
CREATE TABLE IF NOT EXISTS operation_errors (
 task TEXT NOT NULL, item TEXT NOT NULL, message TEXT NOT NULL,
 PRIMARY KEY(task,item)
);

CREATE TABLE IF NOT EXISTS artist_rules (
  label TEXT PRIMARY KEY, names TEXT NOT NULL
);

-- An approval is for an exact ordered list of (file ID, stamp) pairs.
-- A file replacement never inherits a previous sharing decision.
CREATE TABLE IF NOT EXISTS album_seeds (
  hash TEXT PRIMARY KEY, members TEXT NOT NULL, ready INTEGER NOT NULL DEFAULT 0
);

CREATE TABLE IF NOT EXISTS album_metainfo(
 hash TEXT PRIMARY KEY REFERENCES album_seeds(hash) ON DELETE CASCADE,
 metainfo BLOB NOT NULL
);
CREATE TABLE IF NOT EXISTS album_profiles(
 hash TEXT PRIMARY KEY REFERENCES album_seeds(hash) ON DELETE CASCADE,
 options TEXT NOT NULL
);
CREATE TABLE IF NOT EXISTS album_settings(
 id INTEGER PRIMARY KEY CHECK(id=1), auto INTEGER NOT NULL DEFAULT 0 CHECK(auto IN (0,1)),
 profiles TEXT NOT NULL DEFAULT '{"small_pieces":true,"artwork":true,"unified":true,"dual":true,"compact":null,"standard":true,"original":false}',
 revision INTEGER NOT NULL DEFAULT 0
);
INSERT OR IGNORE INTO album_settings(id) VALUES(1);
UPDATE album_settings SET profiles=json_insert(profiles,'$.small_pieces',json('true'))
 WHERE json_valid(profiles) AND json_type(profiles,'$.small_pieces') IS NULL;
CREATE TABLE IF NOT EXISTS saved_recordings(
 remote TEXT PRIMARY KEY, version TEXT NOT NULL, target INTEGER NOT NULL,
 upgrade INTEGER NOT NULL, original INTEGER NOT NULL, title TEXT NOT NULL,
 economy INTEGER NOT NULL DEFAULT 0, file_id TEXT UNIQUE, quality INTEGER, state TEXT NOT NULL, retry INTEGER DEFAULT 0
);
CREATE TABLE IF NOT EXISTS album_variants(
 hash TEXT NOT NULL REFERENCES album_seeds(hash) ON DELETE CASCADE,
 track TEXT NOT NULL, stamp TEXT NOT NULL, variants TEXT NOT NULL,
 PRIMARY KEY(hash,track)
);
CREATE TABLE IF NOT EXISTS track_originals (
 file_id TEXT PRIMARY KEY REFERENCES files(id) ON DELETE CASCADE,
 path TEXT UNIQUE NOT NULL, stamp TEXT NOT NULL
);

CREATE TABLE IF NOT EXISTS playlists (
 id INTEGER PRIMARY KEY AUTOINCREMENT, version INTEGER NOT NULL DEFAULT 1,
 name TEXT NOT NULL, content TEXT NOT NULL
);
CREATE TABLE IF NOT EXISTS playlist_changes (
 request TEXT PRIMARY KEY, playlist INTEGER NOT NULL
);
CREATE INDEX IF NOT EXISTS listening_dates ON listening_events(at_ms,seq)
 WHERE kind IN ('heard','finish') AND at_ms IS NOT NULL;
CREATE TABLE IF NOT EXISTS listening_details (
 event INTEGER PRIMARY KEY REFERENCES listening_events(seq) ON DELETE CASCADE,
 details TEXT NOT NULL
);
CREATE TABLE IF NOT EXISTS library_additions (
 file_id TEXT PRIMARY KEY REFERENCES files(id) ON DELETE CASCADE,
 added INTEGER NOT NULL DEFAULT (unixepoch())
);
CREATE TRIGGER IF NOT EXISTS remember_addition AFTER INSERT ON files
BEGIN INSERT INTO library_additions(file_id) VALUES(NEW.id); END;

CREATE TABLE IF NOT EXISTS track_gain (
 file_id TEXT PRIMARY KEY, stamp TEXT NOT NULL, db REAL NOT NULL, peak REAL NOT NULL
);

-- Explicit owner opt-in for public community metadata only.
CREATE TABLE IF NOT EXISTS mesh_volunteer (
 id INTEGER PRIMARY KEY CHECK(id=1),
 enabled INTEGER NOT NULL DEFAULT 0 CHECK(enabled IN (0,1)),
 quota_mib INTEGER NOT NULL DEFAULT 16 CHECK(quota_mib BETWEEN 1 AND 1048576),
 revision INTEGER NOT NULL DEFAULT 0
);
INSERT OR IGNORE INTO mesh_volunteer(id) VALUES(1);

CREATE TABLE IF NOT EXISTS track_waveform (
 file_id TEXT PRIMARY KEY, stamp TEXT NOT NULL, levels BLOB NOT NULL
);

-- Public signed music cards. Sharing, reading and volunteer storage are independent.
CREATE TABLE IF NOT EXISTS mesh_sharing(
 id INTEGER PRIMARY KEY CHECK(id=1), revision INTEGER NOT NULL DEFAULT 0,
 mode TEXT NOT NULL DEFAULT 'off' CHECK(mode IN ('off','selected','all')),
 receive INTEGER NOT NULL DEFAULT 0, report TEXT NOT NULL DEFAULT '{}'
);
INSERT OR IGNORE INTO mesh_sharing(id) VALUES(1);
-- Local random handle for the private community-sync snapshot. Survives opt-out.
CREATE TABLE IF NOT EXISTS mesh_publications(
 file_id TEXT PRIMARY KEY REFERENCES files(id),
 token TEXT NOT NULL UNIQUE DEFAULT (lower(hex(randomblob(16))))
);
CREATE TABLE IF NOT EXISTS mesh_selected(file_id TEXT PRIMARY KEY,stamp TEXT NOT NULL);
CREATE TABLE IF NOT EXISTS mesh_trust(author TEXT PRIMARY KEY,policy TEXT NOT NULL CHECK(policy IN ('trusted','blocked')));

-- Local owner decisions survive temporary unavailability and reader restarts.
CREATE TABLE IF NOT EXISTS recording_matches (
 a TEXT NOT NULL REFERENCES files(id), b TEXT NOT NULL REFERENCES files(id),
 equivalent INTEGER NOT NULL CHECK(equivalent IN (0,1)),
 PRIMARY KEY(a,b), CHECK(a<b)
);
CREATE TABLE IF NOT EXISTS revision_layers (
 seq INTEGER PRIMARY KEY REFERENCES revisions(seq),
 base TEXT NOT NULL, provider TEXT NOT NULL, pins TEXT NOT NULL, tags TEXT NOT NULL
);

-- Private per-file credits and collection-wide group rosters.
CREATE TABLE IF NOT EXISTS track_participants(
 file_id TEXT PRIMARY KEY REFERENCES files(id), performers TEXT, composers TEXT
);
CREATE TABLE IF NOT EXISTS group_members(
 artist_key TEXT PRIMARY KEY, names TEXT NOT NULL
);

-- Background artwork and loudness updates refresh /tracks but do not
-- invalidate a pending decision on credits or recording identity.
CREATE TABLE IF NOT EXISTS recording_state (
 id INTEGER PRIMARY KEY CHECK(id=1), version INTEGER NOT NULL
);
INSERT OR IGNORE INTO recording_state SELECT id,version FROM catalog_state;
CREATE TRIGGER IF NOT EXISTS recording_added AFTER INSERT ON files
BEGIN UPDATE recording_state SET version=version+1; END;
CREATE TRIGGER IF NOT EXISTS recording_removed AFTER DELETE ON files
BEGIN UPDATE recording_state SET version=version+1; END;
-- Moving a file can change a compilation grouped by folder.
CREATE TRIGGER IF NOT EXISTS recording_moved AFTER UPDATE OF path ON files WHEN OLD.path IS NOT NEW.path
BEGIN UPDATE recording_state SET version=version+1; END;
CREATE TRIGGER IF NOT EXISTS recording_changed AFTER UPDATE ON files
WHEN OLD.stamp IS NOT NEW.stamp OR OLD.available IS NOT NEW.available
 OR json_remove(OLD.tags,'$.energy','$.audioError','$.audioRetry')
 IS NOT json_remove(NEW.tags,'$.energy','$.audioError','$.audioRetry')
BEGIN UPDATE recording_state SET version=version+1; END;
CREATE TRIGGER IF NOT EXISTS recording_revised AFTER INSERT ON revisions
BEGIN UPDATE recording_state SET version=version+1; END;

-- Synchronize public torrent references even if the track tags did not change.
CREATE TRIGGER IF NOT EXISTS mesh_album_ready AFTER UPDATE OF ready ON album_seeds WHEN NEW.ready<>OLD.ready
BEGIN UPDATE catalog_state SET version=version+1; END;
CREATE TRIGGER IF NOT EXISTS mesh_album_added AFTER INSERT ON album_seeds WHEN NEW.ready=1
BEGIN UPDATE catalog_state SET version=version+1; END;
CREATE TRIGGER IF NOT EXISTS mesh_album_revoked AFTER DELETE ON album_seeds
BEGIN UPDATE catalog_state SET version=version+1; END;

CREATE TABLE IF NOT EXISTS artist_seeds(
 artist TEXT PRIMARY KEY, hash TEXT NOT NULL UNIQUE, folder TEXT NOT NULL,
 manifest TEXT NOT NULL, secret BLOB NOT NULL, metainfo BLOB NOT NULL,
 approved INTEGER NOT NULL, ready INTEGER NOT NULL
);
CREATE TRIGGER IF NOT EXISTS artist_added AFTER INSERT ON artist_seeds
BEGIN UPDATE catalog_state SET version=version+1; END;
CREATE TRIGGER IF NOT EXISTS artist_changed AFTER UPDATE ON artist_seeds
BEGIN UPDATE catalog_state SET version=version+1; END;
