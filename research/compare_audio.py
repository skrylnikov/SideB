"""Small-library diagnostic. Run from SideB root with NumPy and FFmpeg.
Read-only, offline. Prints aggregate metrics and never saves audio or features.
"""
import json
import sqlite3
import subprocess
from contextlib import closing
from pathlib import Path
from time import perf_counter

import numpy as np


def clip(path, start, rate):
    fmt = "s16le" if rate == 8000 else "f32le"
    data = subprocess.check_output([
        "ffmpeg", "-nostdin", "-v", "error", "-protocol_whitelist", "file",
        "-format_whitelist", "mp3,flac,ogg,mov,mp4,m4a,3gp,3g2,mj2,wav,ape,wv",
        "-ss", str(start), "-i", path, "-vn", "-t", "10",
        "-ac", "1", "-ar", str(rate), "-f", fmt, "pipe:1",
    ], timeout=45)
    if rate == 8000:
        return np.frombuffer(data, "<i2") / 32768
    return np.frombuffer(data, "<f4")


def energy(samples):
    # Formula from src/sound.rs, applied to the same windows as the DSP baseline.
    frames = samples.reshape(-1, 400)
    rms = np.sqrt((frames**2).mean(1))
    loudness = np.sqrt((frames**2).mean())
    pulse = np.maximum(0, np.diff(rms, prepend=0)).mean() / max(loudness, .001)
    high = np.sqrt((np.diff(frames, axis=1)**2).sum() / max((frames**2).sum(), 1e-8))
    return .4 * min(loudness*5, 1) + .35 * min(high, 1) + .25 * min(pulse*4, 1)


freqs = np.fft.rfftfreq(2048, 1/16000)
edges = np.geomspace(80, 7900, 33)
bands = [(freqs >= a) & (freqs < b) for a, b in zip(edges, edges[1:])]


def spectrum(samples):
    frames = np.lib.stride_tricks.sliding_window_view(samples, 2048)[::512]
    power = abs(np.fft.rfft(frames * np.hanning(2048)))**2
    y = np.log(1e-7 + np.array([power[:, band].mean(1) for band in bands]))
    return np.r_[y.mean(1)-y.mean(), y.std(1), abs(np.diff(y)).mean(1)]


def unit(x):
    return x / np.maximum(np.linalg.norm(x, axis=-1, keepdims=True), 1e-10)


def standardize(x):
    axes = tuple(range(x.ndim-1))
    return unit((x-x.mean(axes))/np.maximum(x.std(axes), 1e-8))


def distances(a, b):
    if a.ndim == 1:
        return abs(a[:, None] - b[None, :])
    return 1 - unit(a) @ unit(b).T


def neighbors(x):
    d = distances(x, x)
    np.fill_diagonal(d, np.inf)
    return d.argsort()[:, :5]


def overlap(a, b):
    return round(float(np.mean([len(set(i) & set(j))/5 for i, j in zip(a, b)])), 4)


def compare(x, albums):
    assert np.isfinite(x).all()
    early, mid, late = x[:, 0], x[:, 1], x[:, 2]
    ranked = distances(early, late).argsort()
    ranks = np.where(ranked == np.arange(len(x))[:, None])[1] + 1
    near = neighbors(x.mean(1))
    return dict(top1=int(sum(ranks == 1)), top5=int(sum(ranks <= 5)),
                median_rank=float(np.median(ranks)),
                outer_overlap=overlap(neighbors(early), neighbors(late)),
                mid_vs_three=overlap(neighbors(mid), near),
                same_album=float(np.mean(albums[near] == albums[:, None])))


def main():
    with closing(sqlite3.connect("file:data/sideb.db?mode=ro", uri=True)) as db:
        rows = db.execute("""SELECT path, json_extract(tags,'$.duration'),
            json_extract(tags,'$.album') FROM files WHERE available=1 ORDER BY id""").fetchall()
    if len(rows) > 2000:
        raise SystemExit("Use a smaller sample for the quadratic diagnostic")
    vals, vectors, halves, names = [], [], [], []
    start = perf_counter()
    for path, duration, album in rows:
        if not duration or duration < 36 or Path(path).resolve() != Path(path):
            continue
        chunks = [duration * f - 5 for f in (.2, .5, .8)]
        try:
            raw = [clip(path, s, 16000) for s in chunks]
            low = [clip(path, s, 8000) for s in chunks]
        except subprocess.CalledProcessError:
            continue
        if any(len(x) != 160000 for x in raw) or any(len(x) != 80000 for x in low):
            continue
        names.append(album)
        vals.append([energy(x) for x in low])
        vectors.append([spectrum(x) for x in raw])
        halves.append([[spectrum(x[:80000]), spectrum(x[80000:])] for x in raw])
    n = len(names)
    if n < 6:
        raise SystemExit("Need at least six usable tracks")
    albums = np.array(names)
    x = standardize(np.array(halves))
    def agreement(a):
        return overlap(neighbors(a[:, 0]), neighbors(a[:, 1]))
    print(json.dumps(dict(
        tracks=n, skipped=len(rows)-n, seconds=round(perf_counter()-start, 2),
        same_album_chance=float(np.mean([((albums == a).sum()-1)/(n-1) for a in albums])),
        energy=compare(np.array(vals), albums),
        dsp=compare(standardize(np.array(vectors)), albums),
        split_single=[agreement(x[:, i]) for i in range(3)],
        split_three=agreement(x.mean(1)),
    ), indent=2))


if __name__ == "__main__":
    main()
