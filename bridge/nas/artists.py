"""Build the read-only SideB artist catalog from the verified Embeat snapshot."""
import sqlite3
from pathlib import Path
import duckdb

dst = Path("/state/artists.db")
tmp = dst.with_suffix(".building")
if dst.exists():
    raise SystemExit(0)

tmp.unlink(missing_ok=True)
with duckdb.connect(config={"threads": 2, "memory_limit": "600MB"}) as source, sqlite3.connect(tmp) as db:
    db.executescript("""
        PRAGMA journal_mode=OFF;
        PRAGMA synchronous=OFF;
        PRAGMA cache_size=-160000;
        PRAGMA temp_store=FILE;
        CREATE TABLE tracks (name TEXT, artist TEXT, artist_id TEXT, album TEXT, album_id TEXT, year INTEGER,
            title TEXT, track_id TEXT, isrc TEXT, seconds INTEGER, genres TEXT, tempo INTEGER, energy REAL);
    """)
    for i in range(3):
        rows = source.execute("""SELECT lower(trim(artist_name)), artist_name, artist_id, album_name, album_id,
            nullif(release_year,0), track_name, track_id, isrc, duration, artist_genres, tempo, energy
            FROM read_parquet(?)""", [f"/state/tracks-{i}.parquet"])
        while chunk := rows.fetchmany(20000):
            db.executemany("INSERT INTO tracks VALUES (?,?,?,?,?,?,?,?,?,?,?,?,?)", chunk)
        db.commit()
        print(i, db.total_changes, tmp.stat().st_size, flush=True)
    assert db.total_changes == 45059660
    db.execute("CREATE INDEX artist_name ON tracks(name)")
    assert db.execute("SELECT 1 FROM tracks WHERE name='bruno mars' AND track_id='2plbrEY59IikOBgBGLjaoe'").fetchone()
    db.commit()
db.close()
tmp.chmod(0o644)
tmp.rename(dst)
print(dst, dst.stat().st_size)
