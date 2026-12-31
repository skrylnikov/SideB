# /// script
# requires-python = ">=3.11"
# dependencies = ["duckdb==2.0.1"]
# ///
"""Local track lookup over Embeat Parquet. Never emit a public edition."""
import argparse
import os
import json
from pathlib import Path
import re
import tempfile
import subprocess
import shutil

import duckdb

REPO = "GD-Studio/embeat_45m_spotify_tracks"
REVISION = "ae53c75e3ebc1c22de80d56abc179cdaf9efba2a"
FILES = [f"train-{i:05d}-of-00003.parquet" for i in range(3)]


def lookup(files, *, isrc=None, track_id=None, artist=None, title=None, seconds=None):
    if isrc is not None:
        code = isrc.replace("-", "").strip().upper()
        if not re.fullmatch("[A-Z]{2}[A-Z0-9]{3}[0-9]{7}", code):
            raise ValueError("Invalid ISRC")
        where, values = "upper(replace(isrc, '-', '')) = ?", [code]
    elif track_id is not None:
        if not re.fullmatch("[a-zA-Z0-9]{22}", track_id):
            raise ValueError("Invalid Spotify track ID")
        where, values = "track_id = ?", [track_id]
    else:
        if not artist or not artist.strip() or not title or not title.strip():
            raise ValueError("Specify artist and title")
        where = "lower(trim(artist_name)) = lower(?) AND lower(trim(track_name)) = lower(?)"
        values = [artist.strip(), title.strip()]
    digest = "hash(lower(?), lower(?))" if artist is not None else "hash(?::VARCHAR)"
    if seconds is not None:
        if seconds <= 0:
            raise ValueError("Expected a positive duration in seconds")
        where += " AND abs(duration - ?) <= 3"
        values.append(seconds)

    with duckdb.connect(config={"threads": 2, "memory_limit": "512MB"}) as db:
        sources, paths = [], []
        if index := os.getenv("EMBEAT_INDEX"):
            duration = " AND abs(duration - ?) <= 3" if seconds is not None else ""
            for i in range(len(files)):
                positions = db.execute(f"""
                    SELECT pos FROM read_parquet(?) WHERE h={digest}{duration}
                    ORDER BY popularity DESC NULLS LAST, pos LIMIT 21
                """, [str(Path(index) / f"index-{i}.parquet"), *values]).fetchall()
                if positions:
                    ids = ",".join(str(int(row[0])) for row in positions)
                    sources.append(f"SELECT * FROM read_parquet(?) WHERE pos IN ({ids})")
                    paths.append(str(Path(index) / f"tracks-{i}.parquet"))
        else:
            sources.append("SELECT * FROM read_parquet(?)")
            paths.append([str(f.resolve(strict=True)) for f in files])
        rows = []
        if sources:
            result = db.execute(f"""
                SELECT track_id, track_name, isrc, artist_id, artist_name, artist_genres,
                       artist_popularity, album_id, album_name, nullif(release_year, 0) AS release_year,
                       duration, popularity, explicit, tempo, time_signature, nullif("key", -1) AS "key",
                       mode, danceability, energy, loudness, speechiness, acousticness,
                       instrumentalness, liveness, valence
                FROM ({" UNION ALL ".join(sources)}) WHERE {where}
                ORDER BY popularity DESC NULLS LAST, track_id LIMIT 21
            """, [*paths, *values])
            fields = [col[0] for col in result.description]
            rows = [dict(zip(fields, row)) for row in result.fetchall()]
    return {"source": REPO, "license": "CC BY-NC 4.0", "creator": "GD Studio",
            "url": f"https://huggingface.co/datasets/{REPO}", "truncated": len(rows) > 20,
            "candidates": rows[:20]}


def check(directory):
    files = [directory / name for name in FILES]
    with duckdb.connect() as db:
        for i, file in enumerate(files):
            db.sql("""
                SELECT ? AS track_id, 'Тишина' AS track_name, 'ZZABC2400001' AS isrc,
                  'artist' AS artist_id, 'Тест' AS artist_name, 'demo' AS artist_genres,
                  0.3::FLOAT AS artist_popularity, ? AS album_id, 'Альбом' AS album_name,
                  0 AS release_year, ? AS duration, 0.1::FLOAT AS popularity, 0 AS explicit,
                  100 AS tempo, 4 AS time_signature, -1 AS "key", 0 AS mode,
                  0.5 AS danceability, 0.4 AS energy, -5 AS loudness, 0 AS speechiness,
                  0 AS acousticness, 0 AS instrumentalness, 0 AS liveness, 0.2 AS valence
            """, params=[str(i) * 22, str(i), 120 + 10*i]).to_parquet(str(file))
    assert len(lookup(files, isrc="zz-abc-24-00001")["candidates"]) == 3
    assert lookup(files, track_id="2"*22)["candidates"][0]["duration"] == 140
    matches = lookup(files, artist="тест", title="ТИШИНА", seconds=131)["candidates"]
    assert len(matches) == 1 and matches[0]["release_year"] is None and matches[0]["key"] is None
    assert not lookup(files, artist="тест", title="Тишина", seconds=200)["candidates"]
    print("OK: 3 Parquet files, duplicate ISRC, ID, duration, Unicode, missing year and key")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--root", type=Path, default=Path(os.getenv("EMBEAT_ROOT", "bridge-data/embeat")))
    group = parser.add_mutually_exclusive_group(required=True)
    group.add_argument("--isrc")
    group.add_argument("--track-id")
    group.add_argument("--artist")
    group.add_argument("--check", action="store_true")
    group.add_argument("--download", action="store_true")
    parser.add_argument("--title")
    parser.add_argument("--seconds", type=int)
    args = parser.parse_args()
    if args.download:
        hf = shutil.which("hf") or Path(__file__).resolve().parents[1] / ".venv-index/bin/hf"
        if not Path(hf).is_file():
            parser.error("Install the Hugging Face CLI and run hf auth login")
        raise SystemExit(subprocess.call([hf, "download", REPO, "--repo-type", "dataset",
            "--revision", REVISION, "--local-dir", args.root, "--include", "data/*.parquet",
            "README.md", "artist_genre_map.json", "--max-workers", "1"]))
    if args.check:
        os.environ.pop("EMBEAT_INDEX", None)
        with tempfile.TemporaryDirectory() as tmp:
            check(Path(tmp))
    else:
        if bool(args.title) != bool(args.artist):
            parser.error("--artist and --title must be used together")
        files = [args.root / "data" / name for name in FILES]
        try:
            query = dict(isrc=args.isrc, track_id=args.track_id, artist=args.artist,
                         title=args.title, seconds=args.seconds)
            print(json.dumps(lookup(files, **query), ensure_ascii=False, allow_nan=False))
        except (ValueError, OSError, duckdb.Error) as exc:
            parser.error(str(exc))
