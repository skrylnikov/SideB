"""Read-only SideB codec comparison. Run from the repository root on Linux or macOS."""
import collections
import os
import random
import sqlite3
import statistics
import subprocess
import sys
import tempfile
import time
from pathlib import Path

PROFILES = [
    ("libopus", 128, "opus"), ("libopus", 160, "opus"),
    ("aac", 128, "ipod"), ("aac", 160, "ipod"), ("aac", 192, "ipod"),
    ("libmp3lame", 256, "mp3"),
]


def measure(path, duration, codec, rate, container):
    with tempfile.TemporaryDirectory() as tmp:
        target = Path(tmp) / "sample"
        start = time.monotonic()
        subprocess.run([
            "ffmpeg", "-nostdin", "-v", "error", "-y", "-threads", "1",
            "-ss", str(duration * .4), "-protocol_whitelist", "file",
            "-i", path, "-t", "24", "-map", "0:a:0", "-ac", "2",
            "-map_metadata", "-1", "-c:a", codec, "-b:a", f"{rate}k",
            "-f", container,
            *(["-movflags", "+faststart"] if container == "ipod" else []),
            str(target),
        ], check=True, timeout=30)
        return target.stat().st_size / 3000, time.monotonic() - start


def main(database):
    rng = random.Random(437)
    albums = collections.defaultdict(list)
    db = sqlite3.connect(Path(database).resolve().as_uri() + "?mode=ro", uri=True)
    for path, duration, album in db.execute("""
        SELECT path, json_extract(tags,'$.duration'), json_extract(tags,'$.album')
        FROM files WHERE available AND json_extract(tags,'$.format')='flac'
        AND json_extract(tags,'$.duration')>70 ORDER BY path
    """):
        if os.path.isfile(path):
            albums[album].append((path, duration))
    db.close()
    if not albums:
        raise SystemExit("No readable FLAC tracks over 70 seconds")
    profiles = PROFILES.copy()
    stats = collections.defaultdict(list)
    for album in rng.sample(list(albums), min(24, len(albums))):
        path, duration = rng.choice(albums[album])
        rng.shuffle(profiles)
        for codec, rate, container in profiles:
            stats[codec, rate].append(measure(path, duration, codec, rate, container))
    print("codec target_kbps samples mean_kbps min_kbps max_kbps median_s total_s MB_per_4min")
    for (codec, rate), values in sorted(stats.items()):
        b, t = zip(*values)
        mean = statistics.mean(b)
        print(codec, rate, len(b), *(round(v, 3) for v in (
            mean, min(b), max(b), statistics.median(t), sum(t), mean * .03)))


if __name__ == "__main__":
    main(sys.argv[1] if len(sys.argv) > 1 else "data/sideb.db")
