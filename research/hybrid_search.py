"""Read-only SideB experiment. All indexes are in RAM. Run from the project root."""
from collections import Counter, defaultdict
from contextlib import closing
from hashlib import sha256
import json
from pathlib import Path
import re
import sqlite3
import unicodedata

import numpy as np
import tantivy as tv

from vector_routes import centers, unit

FIELDS = ("artist", "album", "title")
SHARDS = 16


def norm(s):
    return " ".join(re.findall(r"[^\W_]+", unicodedata.normalize("NFKC", s).casefold().replace("ё", "е")))


def read():
    with closing(sqlite3.connect("file:data/sideb.db?mode=ro", uri=True)) as db:
        rows = db.execute("SELECT id, stamp, metadata FROM catalog_files ORDER BY id").fetchall()
    docs, vectors = [], []
    for key, stamp, raw in rows:
        digest = sha256(f"{key}:{stamp}".encode()).hexdigest()
        path = Path("data/features-v1-clap") / f"{digest}.npy"
        if path.exists():
            x = np.load(path, allow_pickle=False)
            assert x.shape == (3, 512) and np.isfinite(x).all()
            docs.append(json.loads(raw))
            vectors.append(unit(x).mean(0))
    return docs, unit(np.stack(vectors))


def index(rows, fields):
    schema = tv.SchemaBuilder()
    schema.add_unsigned_field("rid", stored=True)
    for f in fields:
        schema.add_text_field(f)
    idx = tv.Index(schema.build())
    writer = idx.writer(heap_size=16_000_000, num_threads=1)
    for i, row in enumerate(rows):
        doc = tv.Document(**{f: norm(row[f]) for f in fields})
        doc.add_unsigned("rid", i)
        writer.add_document(doc)
    writer.commit()
    idx.reload()
    return idx


def search(idx, terms, mode="exact", limit=10):
    def clause(f, word):
        if mode == "exact":
            return tv.Query.term_query(idx.schema, f, word)
        return tv.Query.fuzzy_term_query(idx.schema, f, word, distance=int(mode=="fuzzy"),
                                         prefix=mode=="prefix")
    q = tv.Query.boolean_query([(tv.Occur.Must, clause(*v)) for v in terms])
    s = idx.searcher()
    return [s.doc(addr).get_first("rid") for _, addr in s.search(q, limit=limit).hits]


def text_lab(docs):
    idx = index(docs, FIELDS)
    rows = [tuple(norm(d[f]) for f in FIELDS) for d in docs]
    postings = defaultdict(set)
    queries, typo = [], []
    for i, row in enumerate(rows):
        for f, text in zip(FIELDS, row):
            for token in text.split():
                postings[f, token].add(i)
        words = [max(text.split(), key=len, default="") for text in row]
        for j in (0, 1):
            if words[j] and words[2]:
                queries.append((i, [(FIELDS[j], words[j]), ("title", words[2])]))
        if len(words[2]) >= 6:
            word = words[2]
            typo.append((i, word[:2]+word[3:]))
    with closing(sqlite3.connect(":memory:")) as db:
        db.execute("CREATE VIRTUAL TABLE docs USING fts5(artist,album,title, tokenize='unicode61 remove_diacritics 0')")
        db.executemany("INSERT INTO docs VALUES(?,?,?)", rows)

        def fts(terms, prefix=False):
            query = " AND ".join(f'{f}:"{w}"'+("*" if prefix else "") for f,w in terms)
            return [r[0] for r in db.execute(
                "SELECT rowid-1 FROM docs WHERE docs MATCH ? ORDER BY rank,rowid LIMIT 10", (query,))]

        print("known-item top10 hits: queries, SQLite, Tantivy")
        for label, cases, mode in [
            ("field AND", queries, "exact"),
            ("prefix", [(i,[("title", norm(docs[i]["title"]).split()[0][:4])])
                        for i in range(len(docs)) if len(norm(docs[i]["title"]).split(" ")[0])>=5], "prefix"),
            ("deleted char", [(i,[("title", t)]) for i,t in typo], "fuzzy")]:
            print(label, len(cases), sum(i in fts(q,mode=="prefix") for i,q in cases),
                  sum(i in search(idx,q,mode) for i,q in cases))
        print("typo, Tantivy exact control", sum(i in search(idx,[("title", t)]) for i,t in typo))
        for mode, q in [("exact",[("artist","земфира"),("title","кукушка")]),
                        ("fuzzy",[("artist","зимфира")]), ("prefix",[("artist","земф")])]:
            print("example", mode, len(search(idx,q,mode,len(docs))))

    layout = np.random.default_rng(42).integers(SHARDS, size=len(docs))
    routes = []
    for i, q in queries:
        a,b = sorted((postings[t] for t in q), key=len)
        region = lambda ids: {layout[j] for j in ids}
        mask = region(a) & region(b)
        assert layout[i] in mask
        routes.append((len(a)+len(b), len(a), len(mask), len(region(a&b))))
    print("both lists IDs, rare IDs, mask shards, actually matching shards")
    print("mean, p95", np.mean(routes,0).round(2),np.percentile(routes,95,axis=0))
    print("vocabulary, posting entries, biggest posting", len(postings),
          sum(map(len,postings.values())),max(map(len,postings.values())))


def domains():
    # The same document search path for four namespaces, using synthetic data.
    cases = [
        ("music.recording", "artist", "Полюс", "release", "r1"),
        ("cinema.movie", "director", "Лесов", "cut", "c1"),
        ("cinema.episode", "series", "Порт", "season", "s1"),
        ("book.edition", "author", "Орлова", "work", "w1"),
    ]
    for kind, field, value, relation, dest in cases:
        docs = [{"title": "Север", field: v, relation: ref, "year": date}
                for v,ref,date in [(value,dest,2023),("Другой",dest,2023),
                                   (value,"other",2023),(value,dest,None)]]
        idx = index(docs, ("title",field))
        ids = search(idx,[("title","север"),(field,norm(value))])
        assert set(ids) == {0,2,3}
        assert [i for i in ids if docs[i][relation] == dest
                and docs[i]["year"] is not None and docs[i]["year"] >= 2020] == [0]
        print(kind,"OK")


def facets(doc):
    yield "artist", norm(doc["artist"])
    year = doc["date"][:4]
    if year.isdecimal():
        yield "year", year
    aliases = {"рок":"rock", "поп":"pop", "альтернативная музыка":"alternative"}
    for tag in re.split(r"[/;&]",doc["genre"]):
        tag = norm(tag)
        if tag:
            yield "genre", aliases.get(tag, tag)


def filtered(docs, data):
    groups = defaultdict(set)
    for i,d in enumerate(docs):
        for key in facets(d):
            if key[1]:
                groups[key].add(i)
    print("facet count rock after alias", len(groups["genre","rock"]))
    rng = np.random.default_rng(7)
    by_size = defaultdict(list)
    assignments = np.argsort(-(data @ centers(data,32,rng).T),axis=1)
    order = np.argsort(-(data @ data.T),axis=1)
    for key, members in sorted(groups.items()):
        if len(members) < 10:
            continue
        band = "10–29" if len(members)<30 else "30–79" if len(members)<80 else "80+"
        # Query seeds outside each group: e.g. find a different artist's most similar tracks.
        for i in rng.choice(sorted(set(range(len(data)))-members), size=20, replace=False):
            ranked = order[i][order[i]!=i]
            truth = np.array([j for j in ranked if j in members][:10])
            assert len(truth)==10
            near = assignments[i]
            def within(p):
                return np.isin(assignments[truth,:2],near[:p]).any(1).mean()
            by_size[band].append([len(members), *(np.isin(truth,ranked[:n]).mean()
                                                  for n in (10,50,100)),within(4),within(8)])
    print("filter cohort, groups, queries, mean eligible, post10/50/100, local-filter IVF2x4/8")
    for band, records in sorted(by_size.items()):
        print(band,len(records)//20,len(records),np.mean(records,axis=0).round(4))


if __name__ == "__main__":
    docs, data = read()
    print(len(docs),sqlite3.sqlite_version,tv.__version__)
    text_lab(docs)
    filtered(docs,data)
    domains()
