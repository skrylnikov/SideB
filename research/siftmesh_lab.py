"""Read-only SideB → disposable SiftMesh catalog. Optional loopback mesh, no audio decoding."""
import argparse
from contextlib import closing
import hashlib
import json
from pathlib import Path
import re
import sqlite3
import subprocess
import sys
import tempfile

import numpy as np


SPACE = "clap-music-3windows-v1"
SCHEMA = {"collection": "sideb.file", "version": 1,
          "fields": {"artist": "text", "title": "text", "album": "text",
                     "year": "integer", "genres": "keywords"},
          "spaces": {SPACE: 512}}


def catalog():
    with closing(sqlite3.connect("file:data/sideb.db?mode=ro", uri=True)) as db:
        rows = db.execute("SELECT id, stamp, metadata FROM catalog_files ORDER BY id").fetchall()
    for i, (key, stamp, raw) in enumerate(rows):
        meta = json.loads(raw)
        fields = {k: meta[k] for k in ("artist", "title", "album") if meta.get(k)}
        year = meta.get("date", "")[:4]
        if len(year) == 4 and year.isdecimal():
            fields["year"] = int(year)
        tags = {s.strip().casefold() for s in re.split(r"[/;&]", meta.get("genre", ""))}
        fields["genres"] = sorted({"rock" if t == "рок" else t for t in tags if t})
        # IDs refer to this snapshot only. Never copy paths, credentials or user history.
        doc = {"op": "put", "id": f"row-{i:08d}", "revision": 1, "fields": fields}
        digest = hashlib.sha256(f"{key}:{stamp}".encode()).hexdigest()
        path = Path("data/features-v1-clap") / f"{digest}.npy"
        if path.is_file():
            x = np.load(path, allow_pickle=False)
            assert x.shape == (3, 512) and np.isfinite(x).all()
            mean = (x / np.maximum(np.linalg.norm(x, axis=1, keepdims=True), 1e-12)).mean(0)
            if np.linalg.norm(mean) > 0:
                doc["vectors"] = {SPACE: mean.tolist()}
        yield doc


def compare(binary, root, mesh=False, multi=False):
    schema = root / "schema.json"
    schema.write_text(json.dumps(SCHEMA))

    def run(command, records):
        lines = "".join(json.dumps(r, ensure_ascii=False)+"\n" for r in records)
        p = subprocess.run([binary, root/"catalog.db", schema, command], input=lines,
                           text=True, stdout=subprocess.PIPE, check=True)
        return [json.loads(line) for line in p.stdout.splitlines()]

    docs = list(catalog())
    assert docs, "Need a local SideB library"
    inserted = run("import", docs)
    replayed = run("import", docs)
    assert inserted == [{"changed": len(docs)}] and replayed == [{"changed": 0}]
    print("Imported / replayed:", len(docs), 0)
    queries = []
    if any(d["fields"].get("artist") == "Земфира" for d in docs):
        cases = [{"text": {"value": s, "mode": m, "fields": ["artist"]}, "limit": len(docs)}
                 for s, m in [("земфира", "exact"), ("зимфира", "fuzzy"), ("земф", "prefix")]]
        results = run("search", cases)
        expected = {d["id"] for d in docs if d["fields"].get("artist") == "Земфира"}
        assert all(expected.issubset({r["id"] for r in hits}) for hits in results)
        print("Artist matches (exact / fuzzy / prefix):", *(len(hits) for hits in results))
        queries.extend(dict(q, limit=10) for q in cases)
    indexed = [d for d in docs if "vectors" in d]
    if mesh or multi:
        queries.append({"filters": [{"op": "contains", "field": "genres", "value": "rock"}]})
        for doc in indexed[:10]:
            similar = {"space": SPACE, "target": {"id": doc["id"]}}
            queries.append({"similar": similar})
            for field in ("artist", "album", "title"):
                name = doc["fields"].get(field, "")
                if any(c.isalnum() for c in name):
                    queries.append({"similar": similar, "text": {"value": name, "fields": [field]}})
        files = [root / "records.jsonl", root / "queries.jsonl"]
        for path, rows in zip(files, (docs, queries)):
            path.write_text("".join(json.dumps(r, ensure_ascii=False) + "\n" for r in rows))
        lab = binary.parents[2] / "lab/mesh_smoke.py"
        options = ["--multi"] if multi else []
        subprocess.run([sys.executable, lab, *options, "--catalog", schema, *files], check=True)
    if not indexed:
        print("No CLAP cache, skipped vector comparison")
        return
    vectors = np.array([d["vectors"][SPACE] for d in indexed], dtype=np.float64)
    vectors /= np.linalg.norm(vectors, axis=1, keepdims=True)
    filters = [{"op": "contains", "field": "genres", "value": "rock"},
               {"op": "range", "field": "year", "min": 2010}]
    mask = np.array(["rock" in d["fields"]["genres"] and d["fields"].get("year",0) >= 2010
                     for d in indexed])
    seeds = np.random.default_rng(42).permutation(len(indexed))[:100]
    requests = [{"filters": filters, "similar": {"space": SPACE, "target": {"id": indexed[i]["id"]}}}
                for i in seeds]
    outputs = run("search", requests)
    assert len(outputs) == len(requests)
    for i, hits in zip(seeds, outputs):
        order = np.argsort(-(vectors @ vectors[i]), kind="stable")
        wanted = [indexed[j]["id"] for j in order if j != i and mask[j]][:10]
        assert [h["id"] for h in hits] == wanted
    print("CLAP vectors, eligible, exact filtered top-10 lists:",len(indexed),int(mask.sum()),len(outputs))


if __name__ == "__main__":
    parser = argparse.ArgumentParser()
    parser.add_argument("--binary", type=Path, default=Path("../SiftMesh/target/debug/siftmesh"))
    mode = parser.add_mutually_exclusive_group()
    mode.add_argument("--mesh", action="store_true", help="compare against local replica nodes after publisher exits")
    mode.add_argument("--multi", action="store_true", help="split the snapshot into two overlapping catalogs on loopback")
    args = parser.parse_args()
    with tempfile.TemporaryDirectory() as folder:
        compare(args.binary.resolve(strict=True), Path(folder), args.mesh, args.multi)
