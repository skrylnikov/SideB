"""Read-only SideB metadata diagnostic. No network, stored fingerprints or audio output."""
import argparse
import collections
import json
import sqlite3
import struct
import subprocess
import time
from concurrent.futures import ThreadPoolExecutor
from contextlib import closing
from statistics import median


def catalog(db):
    with closing(sqlite3.connect(f"file:{db}?mode=ro", uri=True)) as conn:
        conn.execute("BEGIN")
        print("groups: status, groups, files, one-file groups")
        for row in conn.execute("""
            WITH g AS (SELECT album_key, count(*) n FROM catalog_files GROUP BY album_key)
            SELECT coalesce(status,'unchecked'), count(*), sum(n), sum(n=1)
            FROM g LEFT JOIN album_checks USING(album_key) GROUP BY status"""):
            print(*row)
        rows = conn.execute("SELECT path, tags, length(cast(metadata AS BLOB)) FROM catalog_files ORDER BY id").fetchall()
    print("files, mean JSON bytes:", len(rows), round(sum(r[2] for r in rows)/max(len(rows), 1)))
    tags = [json.loads(t) for _, t, _ in rows]
    print("files sharing a key (including first occurrence)")
    for fields in [("title",), ("artist", "title"), ("artist", "title", "duration")]:
        def key(t):
            return tuple(round(t[f]) if f == "duration" else t[f].strip().casefold() for f in fields)
        counts = collections.Counter(key(t) for t in tags)
        print(fields, sum(n for n in counts.values() if n > 1))
    return [(p, t) for (p, _, _), t in zip(rows, tags)]


def fpcalc(tool, path, mode):
    cmd = [tool, "-algorithm", "2", "-length", "120", "-json"]
    if mode != "size":
        cmd.append("-raw")
    if mode in ("original", "size"):
        output = subprocess.check_output(cmd + [path], stderr=subprocess.DEVNULL)
    else:
        # Keep the transient MP3 in memory. Give fpcalc >120 s to avoid early EOF.
        mp3 = subprocess.check_output([
            "ffmpeg", "-nostdin", "-v", "error", "-protocol_whitelist", "file",
            "-ss", "2" if mode == "trim" else "0", "-i", path, "-t", "122",
            "-map", "0:a:0", "-map_metadata", "-1", "-c:a", "libmp3lame",
            "-b:a", "128k", "-f", "mp3", "pipe:1"], stderr=subprocess.DEVNULL)
        output = subprocess.check_output(cmd + ["-"], input=mp3, stderr=subprocess.DEVNULL)
    fp = json.loads(output)["fingerprint"]
    if mode == "size":
        return len(fp)
    if len(fp) < 900:
        raise ValueError("short fingerprint")
    return int.from_bytes(struct.pack(f"<{len(fp)}I", *fp), "little")


def bench(tool, rows):
    # Approximate test only. This is not the AcoustID scoring function.
    paths = [p for p, t in rows if t["format"] == "flac" and t["duration"] > 128]
    if len(paths) < 2:
        raise ValueError("need at least two FLAC files longer than 128 s")
    print("FLAC >128 s:", len(paths), flush=True)
    mask = (1 << (850 * 32)) - 1
    start = time.monotonic()
    with ThreadPoolExecutor(max_workers=3) as pool:
        def collect(mode):
            values = list(pool.map(lambda p: fpcalc(tool, p, mode), paths))
            print(mode, "elapsed total s", round(time.monotonic()-start, 2), flush=True)
            return values
        original = collect("original")
        sizes = collect("size")
        print("encoded chars mean/median/max", round(sum(sizes)/len(sizes)), median(sizes), max(sizes))
        for mode in ("mp3", "trim"):
            queries = collect(mode)
            margins = []
            positives = []
            other = []
            for i, q in enumerate(queries):
                target = (q >> (24*32)) & mask
                costs = [min((((ref >> (k*32)) & mask) ^ target).bit_count()
                             for k in range(4, 45)) / (850*32) for ref in original]
                runner = min(costs[:i]+costs[i+1:])
                margins.append(runner-costs[i])
                positives.append(costs[i])
                other.append(runner)
            print("exact raw, unique top1, tie, margin >= .05:",
                  sum(q == ref for q, ref in zip(queries, original)),
                  sum(m > 0 for m in margins), margins.count(0), sum(m >= .05 for m in margins))
            print("median self, max self, median other, min other:",
                  *(round(x, 5) for x in (median(positives), max(positives), median(other), min(other))))


if __name__ == "__main__":
    parser = argparse.ArgumentParser()
    parser.add_argument("--db", default="data/sideb.db")
    parser.add_argument("--fpcalc", help="optional fpcalc executable, requires ffmpeg with libmp3lame")
    args = parser.parse_args()
    library = catalog(args.db)
    if args.fpcalc:
        bench(args.fpcalc, library)
