"""Synthetic SideB read model, SQLite FTS5 and gzip size. No library access."""
import argparse
import gzip
import json
import random
import sqlite3
import tempfile
import time
from contextlib import closing
from pathlib import Path


def run(db, count):
    rng = random.Random(42)
    start = time.monotonic()
    db.execute("CREATE TABLE entry(rid TEXT, edition TEXT, pos INTEGER, artist TEXT, title TEXT, ms INTEGER)")
    db.execute("CREATE VIRTUAL TABLE search USING fts5(artist,title,content='entry',content_rowid='rowid')")
    compressed = plain = 0
    for offset in range(0, count, 10_000):
        rows = []
        batch = bytearray()
        for i in range(offset, min(offset+10_000, count)):
            if i % 10 == 0:
                edition = rng.randbytes(16).hex()
                artist = f"Артист {rng.randrange(20000)}"
            item = dict(rid=rng.randbytes(16).hex(), edition=edition, pos=i%10+1,
                        artist=artist, title=f"Песня {rng.randrange(100000)}", ms=rng.randrange(90000,360001))
            rows.append(tuple(item.values()))
            batch.extend(json.dumps(item, ensure_ascii=False, separators=(",", ":")).encode()+b"\n")
        plain += len(batch)
        compressed += len(gzip.compress(batch, compresslevel=6))
        db.executemany("INSERT INTO entry VALUES(?,?,?,?,?,?)", rows)
        db.commit()
    print("JSONL, gzip bytes", plain, compressed, flush=True)
    for sql in [None, "CREATE UNIQUE INDEX ids ON entry(rid)",
                "CREATE UNIQUE INDEX positions ON entry(edition,pos)",
                "INSERT INTO search(search) VALUES('rebuild')"]:
        if sql:
            db.execute(sql)
            db.commit()
        size = db.execute("SELECT page_size*page_count FROM pragma_page_size(),pragma_page_count()").fetchone()[0]
        print(sql or "table", size, "bytes", round(time.monotonic()-start, 2), "s total", flush=True)
    print("rows, sqlite", db.execute("SELECT count(*) FROM entry").fetchone()[0], sqlite3.sqlite_version)


if __name__ == "__main__":
    parser = argparse.ArgumentParser()
    parser.add_argument("--count", type=int, default=1_000_000)
    args = parser.parse_args()
    with tempfile.TemporaryDirectory() as folder, closing(sqlite3.connect(Path(folder)/"lab.db")) as db:
        run(db, args.count)
