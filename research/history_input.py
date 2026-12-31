"""Read-only input for replay_history.mjs. Pipe stdout directly to the evaluator."""
import gzip
import json
import re
import sqlite3
import sys
from pathlib import Path

root = Path(sys.argv[1] if len(sys.argv) > 1 else "/data")
db = sqlite3.connect((root / "sideb.db").resolve().as_uri() + "?mode=ro", uri=True)
db.execute("BEGIN")
events = db.execute("""SELECT kind, track, at_ms, value, context
    FROM listening_events WHERE at_ms IS NOT NULL ORDER BY at_ms,seq""").fetchall()
if not events:
    sys.exit("No dated events")
offset = events[0][2] - 86400000
tokens = {}


def token(value):
    if not value:
        return None
    if value not in tokens:
        tokens[value] = str(len(tokens) + 1)
    return tokens[value]


tracks = []
for file, raw, added in db.execute("""SELECT id,metadata,added FROM catalog_files
    LEFT JOIN library_additions ON file_id=id ORDER BY id"""):
    t = json.loads(raw)
    artist = token((t.get("artist") or "").strip().lower()) or ""
    genres = [token(g.strip().lower()) for g in re.split("[,;]", t.get("genre") or "") if g.strip()]
    tracks.append(dict(id=token(file), recording=token(t.get("recording")), artist=artist,
                       genre=",".join(genres), energy=t.get("energy"),
                       albumKey=token(t.get("release") or (t.get("albumArtist") or artist, t.get("album"))),
                       added=added*1000-offset if added else None))
db.close()
index = json.loads((root / "lab.json").read_bytes())
sound = dict(ids=[token(i) for i in index["ids"]],
             rankings={k: v for k, v in index["rankings"].items() if k in ("CLAP Music", "DSP")})
timeline = [dict(kind=kind, key=token(key), at=at-offset,
                 value=None if value is None else bool(value),
                 context=json.loads(context) if context else None)
            for kind, key, at, value, context in events]
with gzip.GzipFile(fileobj=sys.stdout.buffer, mode="wb", compresslevel=2, mtime=0) as out:
    out.write(json.dumps(dict(tracks=tracks, events=timeline, sound=sound), separators=(",", ":")).encode())
