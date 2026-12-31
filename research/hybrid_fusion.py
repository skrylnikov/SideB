"""Measure rank changes from per-shard FTS statistics and shallow RRF candidates."""
from collections import Counter
from contextlib import closing
from itertools import chain
import sqlite3

import numpy as np

from hybrid_search import FIELDS, SHARDS, norm, read


def rrf(text, audio, depth):
    score = Counter()
    for ranking in (text, audio):
        for rank, i in enumerate(ranking[:depth], 1):
            score[i] += 1/(60+rank)
    return sorted(score, key=lambda i: (-score[i], i))[:10]


def overlap(reference, approx):
    return len(set(reference[:10]) & set(approx[:10]))/10


def study(db, docs, data):
    rng = np.random.default_rng(42)
    rows = [" ".join(norm(doc[f]) for f in FIELDS) for doc in docs]
    counts = Counter(w for row in rows for w in set(row.split()))
    common = sorted(t for t, n in counts.items() if n >= 10 and len(t) >= 3)
    print("frequent terms",len(common))
    shards = ["s"+str(i) for i in range(SHARDS)]
    assigned = rng.integers(SHARDS, size=len(rows))
    for table in ["whole"]+shards:
        db.execute(f"CREATE VIRTUAL TABLE {table} USING fts5(body, tokenize='unicode61 remove_diacritics 0')")
    for i, row in enumerate(rows):
        for table in ("whole",shards[assigned[i]]):
            db.execute(f"INSERT INTO {table}(rowid,body) VALUES(?,?)",(i+1,row))

    def hits(table, query):
        return db.execute(f"SELECT rank,rowid-1 FROM {table} WHERE {table} MATCH ? ORDER BY rank,rowid",
                          (query,)).fetchall()

    bm, fusion, routing, rerank = [], [], [], []
    for t in common:
        # Single frequent token, then a soft OR against an additional frequent token.
        other = rng.choice([term for term in common if term != t])
        for query in (f'"{t}"', f'"{t}" OR "{other}"'):
            reference = hits("whole",query)
            whole = [i for _,i in reference]
            text = np.zeros(len(rows))
            for rank, i in reference:
                # FTS5 returns negative scores. Scale the best text match to 1.
                text[i] = rank/reference[0][0]
            assert len(whole)>=10
            local = [hits(s,query) for s in shards]
            merged = [i for _,i in sorted(chain.from_iterable(local))]
            assert set(whole)==set(merged)
            bm.append(overlap(whole,merged))
            routing.append(sum(bool(part) for part in local))
            for seed in rng.choice(len(rows),size=10,replace=False):
                audio = (1 + data@data[seed])/2
                by_audio = [int(i) for i in np.argsort(-audio) if i!=seed]
                by_text = [i for i in whole if i!=seed]
                wanted = rrf(by_text,by_audio,None)
                fusion.append([overlap(wanted,rrf(by_text,by_audio,k)) for k in (10,30,50,100)])
                # Different objective. Recompute both features for every union candidate.
                score = 0.3*text + 0.7*audio
                score[seed] = -np.inf
                order = lambda i: (-score[i],i)
                full = sorted(range(len(data)),key=order)
                rerank.append([overlap(full,sorted(set(by_text[:k]+by_audio[:k]),key=order))
                               for k in (10,30,50,100)])
    print("BM25 queries, mean top10 overlap, mean hit shards",len(bm),
          round(float(np.mean(bm)),4),round(float(np.mean(routing)),2))
    print("fusion queries, top10 overlap with full RRF at depths 10 30 50 100",
          len(fusion),np.mean(fusion,axis=0).round(4))
    print("reranked union vs full weighted sum at same depths",np.mean(rerank,axis=0).round(4))


if __name__=="__main__":
    with closing(sqlite3.connect(":memory:")) as db:
        study(db,*read())
