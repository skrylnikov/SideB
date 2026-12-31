"""Offline, aggregate-only routing study. Run from SideB root with numpy and faiss-cpu."""
from collections import defaultdict
from contextlib import closing
from pathlib import Path
import hashlib
import sqlite3

import faiss
import numpy as np


def unit(x):
    return np.ascontiguousarray(x / np.maximum(np.linalg.norm(x, axis=-1, keepdims=True), 1e-12),
                                dtype=np.float32)


def vectors(with_groups=False):
    with closing(sqlite3.connect("file:data/sideb.db?mode=ro", uri=True)) as db:
        rows = db.execute("SELECT id, stamp, album_key FROM catalog_files ORDER BY id").fetchall()
    result = []
    groups = []
    for key, stamp, group in rows:
        digest = hashlib.sha256(f"{key}:{stamp}".encode()).hexdigest()
        path = Path("data/features-v1-clap") / f"{digest}.npy"
        if path.exists():
            x = np.load(path, allow_pickle=False)
            assert x.shape == (3, 512) and np.isfinite(x).all()
            result.append(unit(x).mean(0))
            groups.append(group)
    data = unit(np.stack(result))
    return (data, np.array(groups)) if with_groups else data


def centers(x, k, rng):
    c = x[rng.choice(len(x), k, replace=False)]
    for _ in range(25):
        labels = (x @ c.T).argmax(1)
        sums = np.zeros_like(c)
        np.add.at(sums, labels, x)
        empty = ~sums.any(1)
        sums[empty] = c[empty]
        c = unit(sums)
    return c


def routes(x, q, seed):
    rng = np.random.default_rng(seed)
    c = centers(x, 32, rng)
    assignment = np.argsort(-(x @ c.T), axis=1)
    probe = np.argsort(-(q @ c.T), axis=1)
    for copies in (1, 2):
        for p in (1, 4, 8, 16):
            yield f"IVF-{copies}x{p}", assignment[:, :copies], probe[:, :p]
    # One independent random hyperplane family per table, with a disjoint namespace.
    planes = rng.normal(size=(x.shape[1], 8*5)).astype("f")
    mean = x.mean(0)

    def buckets(data):
        signs = ((data-mean) @ planes > 0).reshape(len(data), 8, 5)
        return signs @ (1 << np.arange(5)) + np.arange(8)*32

    for p in (4, 8):
        yield f"LSH-{p}", buckets(x)[:, :p], buckets(q)[:, :p]


def evaluate(data):
    metrics = defaultdict(list)
    for seed in range(5):
        shuffled = data[np.random.default_rng(seed).permutation(len(data))]
        q, x = shuffled[:len(data)//5], shuffled[len(data)//5:]
        flat = faiss.IndexFlatIP(x.shape[1])
        flat.add(x)
        truth = flat.search(q, 10)[1]
        hnsw = faiss.IndexHNSWFlat(x.shape[1], 16, faiss.METRIC_INNER_PRODUCT)
        hnsw.hnsw.efSearch = 32
        hnsw.add(x)
        found = hnsw.search(q, 10)[1]
        metrics["HNSW"].append([np.mean([np.isin(a, b) for a,b in zip(truth, found)]), np.nan, 1.0])
        for name, assigned, asked in routes(x, q, seed):
            size = max(assigned.max(), asked.max())+1
            by_bucket = np.zeros((size, len(x)), dtype=bool)
            by_bucket[assigned, np.arange(len(x))[:, None]] = True
            hits = by_bucket[asked].any(axis=1)
            recall = np.take_along_axis(hits, truth, axis=1).mean()
            # Exact within buckets. Maximal achievable recall for these routes.
            metrics[name].append([recall, hits.mean(), by_bucket.sum(1).max()/len(x)])
            if name == "IVF-2x8":
                yield hits, truth, assigned, asked
    print("method recall@10 min max fraction_in_union largest_bucket_fraction")
    for name, values in metrics.items():
        rec, fraction, largest = np.array(values).T
        print(name, *(round(float(v), 4) for v in (rec.mean(), rec.min(), rec.max(),
                                                   fraction.mean(), largest.mean())))


def unseen_groups(data, groups):
    # Keep whole original album groups together. Pool queries rather than averaging folds.
    folds = np.random.default_rng(42).permutation(np.unique(groups))
    scores = defaultdict(list)
    for seed, test in enumerate(np.array_split(folds, 5)):
        mask = np.isin(groups, test)
        q, x = data[mask], data[~mask]
        assert len(x) >= 50
        top = np.argsort(-(q @ x.T), axis=1)[:, :50]
        for name, assigned, asked in routes(x, q, seed):
            # For each true neighbor, is any of its buckets in the probed set?
            found = (assigned[top, :, None] == asked[:, None, None, :]).any((2, 3))
            scores[name].append(found)
    print("album holdout, method recall@10 recall@50")
    for name, parts in scores.items():
        hits = np.concatenate(parts)
        print(name, round(float(hits[:, :10].mean()), 4), round(float(hits.mean()), 4))


def outages(trials):
    # Fixed 32 logical shards, independently shuffled sets of distinct owners.
    # Known addresses, one RPC per shard per round, parallel shards, sequential failover.
    print("peers online copies recall avg_attempts avg_payload_KB p95_model_ms")
    for n in (100, 1000, 10000):
        for online, copies in ((1, 1), (.8, 1), (.8, 3), (.05, 3), (.05, 10)):
            rng = np.random.default_rng(42+n)
            measured = []
            for hits, truth, assigned, asked in trials:
                # Match each true top10 ID to each probed shard.
                matches = (assigned[truth, :, None] == asked[:, None, None, :]).any(2)
                assert np.array_equal(matches.any(2), np.take_along_axis(hits, truth, 1))
                for _ in range(50):
                    owners = np.stack([rng.choice(n, copies, replace=False) for _ in range(32)])
                    live = rng.random(n) < online
                    ok = live[owners][asked]
                    served = ok.any(2)
                    failures = np.where(served, ok.argmax(2), copies)
                    attempts = (failures + served).sum(1)
                    # Uniform 30-120ms on success, 300ms per failed attempt.
                    latency = (300*failures + served*rng.uniform(30, 120, served.shape)).max(1)
                    recalled = (matches & served[:, None, :]).any(2).mean(1)
                    # 512 float32 per attempt, responses capped at 10 (32-byte ID + f32).
                    payload = (attempts*2048 + served.sum(1)*360)/1000
                    measured.append(np.stack([recalled, attempts, payload, latency]))
            a, b, c, t = np.concatenate(measured, axis=1)
            print(n, online, copies, *(round(float(v), 4) for v in (a.mean(), b.mean(), c.mean(),
                                                                    np.percentile(t, 95))))


if __name__ == "__main__":
    faiss.omp_set_num_threads(1)
    data, groups = vectors(with_groups=True)
    print("faiss", faiss.__version__, "numpy", np.__version__, "shape", data.shape)
    outages(list(evaluate(data)))
    unseen_groups(data, groups)
