"""Read-only SideB recording probes for SiftMesh. No remote services or media output."""
import argparse
from collections import Counter
from concurrent.futures import ThreadPoolExecutor
from contextlib import closing
import json
from pathlib import Path
import re
import sqlite3
import struct
import subprocess
import tempfile
import uuid

from metadata_lab import fpcalc


def external_ids(text):
    # SideB's recording field only. Release IDs and Last.fm position keys are not evidence.
    match = re.fullmatch(r"(deezer|itunes):([1-9][0-9]*)", text)
    if match and len(match[2]) <= 20 and int(match[2]) < 2**64:
        return {match[1]: match[2]}
    try:
        mbid = uuid.UUID(text)
        if mbid.int and str(mbid) == text.lower():
            return {"musicbrainz": str(mbid)}
    except ValueError:
        pass
    return {}


def catalog():
    with closing(sqlite3.connect("file:data/sideb.db?mode=ro", uri=True)) as db:
        return [(p, json.loads(raw)) for p, raw in db.execute(
            "SELECT path,metadata FROM catalog_files ORDER BY id")]


def fingerprint(tool, path, mode):
    bits = fpcalc(tool, path, mode)
    return list(struct.unpack("<900I", (bits & ((1 << (900 * 32)) - 1)).to_bytes(3600, "little")))


def run(send, tool, limit):
    rows = catalog()
    ids = []
    for _, meta in rows:
        key = external_ids(meta.get("recording") or "")
        if key and meta["duration"] > 0:
            ids.append(dict(duration_ms=round(meta["duration"] * 1000), external_ids=key))
    print("Recording IDs by namespace:", dict(Counter(next(iter(r["external_ids"])) for r in ids)))
    if ids:
        send("publish", changes=[dict(op="put", id=f"ref-{i}", revision=1, fields={}, recording=r)
                                 for i, r in enumerate(ids)])
        outcomes = Counter()
        for i, probe in enumerate(ids):
            result = send("identify", probe=probe)
            if result["status"] == "match":
                assert result["candidates"][0]["id"] == f"ref-{i}"
            outcomes[result["status"]] += 1
        print("Exact ID replay:", dict(outcomes))
    if not tool:
        return
    files = [(path, round(m["duration"] * 1000)) for path, m in rows
             if m["format"] == "flac" and m["duration"] > 128 and Path(path).is_file()][:limit]
    if len(files) < 2:
        raise ValueError("need two readable long FLACs")
    print("Originals:", len(files), flush=True)
    with ThreadPoolExecutor(max_workers=3) as pool:
        def collect(mode):
            fps = pool.map(lambda item: fingerprint(tool, item[0], mode), files)
            return [dict(duration_ms=duration - (2000 if mode == "trim" else 0), chromaprint_v2=fp)
                    for (_, duration), fp in zip(files, fps, strict=True)]

        originals = collect("original")
        send("publish", changes=[dict(op="put", id=f"audio-{i}", revision=1, fields={}, recording=r)
                                 for i, r in enumerate(originals)])
        trials = {}
        for mode in ("mp3", "trim"):
            trials[mode] = collect(mode)
            results = Counter()
            for i, probe in enumerate(trials[mode]):
                response = send("identify", probe=probe)
                status = response["status"]
                if status == "match" and response["candidates"][0]["id"] != f"audio-{i}":
                    status = "wrong_id"
                results[status] += 1
            print(mode, dict(results), flush=True)
        # Withhold the even originals while keeping possible lookalikes in the other half.
        held = range(0, len(files), 2)
        send("publish", changes=[dict(op="delete", id=f"audio-{i}", revision=2) for i in held])
        for mode, probes in trials.items():
            results = Counter(send("identify", probe=probes[i])["status"] for i in held)
            print("held out", mode, dict(results), flush=True)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--binary", type=Path, default=Path("../SiftMesh/target/debug/siftmesh-node"))
    parser.add_argument("--fpcalc", help="enable FLAC and in-memory MP3 comparisons with fpcalc and ffmpeg")
    parser.add_argument("--limit", type=int)
    args = parser.parse_args()
    binary = args.binary.resolve(strict=True)
    with tempfile.TemporaryDirectory() as tmp:
        root = Path(tmp)
        key = root / "node.key"
        writer = subprocess.check_output([binary, "keygen", key], text=True).strip()
        cfg = root / "config.json"
        cfg.write_text(json.dumps(dict(listen="/ip4/127.0.0.1/tcp/0", bootstrap=[], members=[writer],
                                       writer=writer, parts=2, holds=[0, 1], copies=1)))
        schema = root / "schema.json"
        schema.write_text(json.dumps(dict(collection="music.recording", version=1, fields={})))
        with subprocess.Popen([binary, "run", key, root / "test.db", schema, cfg],
                              stdin=subprocess.PIPE, stdout=subprocess.PIPE, text=True) as node:
            assert json.loads(node.stdout.readline())["ready"]

            def send(op, **args):
                print(json.dumps(dict(op=op, **args)), file=node.stdin, flush=True)
                result = json.loads(node.stdout.readline())
                if "error" in result:
                    raise RuntimeError(result["error"])
                return result

            run(send, args.fpcalc, args.limit)


if __name__ == "__main__":
    main()
