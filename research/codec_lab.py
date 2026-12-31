"""Generate an offline SideB codec lab, using only local lossless sources."""
import argparse
import base64
import collections
import json
import random
import sqlite3
import subprocess
import tempfile
import time
from pathlib import Path

from codec_benchmark import PROFILES

SECONDS = 30
RATE = 48000
CANDIDATES = [('libopus', k, 'opus') for k in (24, 32, 48, 64, 80, 96)] + [
    ('aac', 96, 'ipod'), *PROFILES,
]
NAMES = {'libopus': 'Opus', 'aac': 'AAC', 'libmp3lame': 'MP3'}


def run(*args):
    return subprocess.run(['ffmpeg', '-nostdin', '-v', 'error', '-y', *map(str, args)],
                          check=True, stdout=subprocess.PIPE, timeout=60).stdout


def sample(path, offset, tmp):
    # Feed all encoders the exact same PCM, retaining half a second on both sides.
    source = tmp / 'source.wav'
    run('-ss', offset, '-protocol_whitelist', 'file', '-i', path, '-map', '0:a:0',
        '-t', SECONDS + 1, '-ar', RATE, '-ac', 2, '-map_metadata', -1,
        '-c:a', 'pcm_f32le', source)
    return source


def decoded(path):
    pcm = run('-protocol_whitelist', 'file', '-i', path, '-map', '0:a:0',
              '-ar', RATE, '-ac', 2, '-f', 'f32le', 'pipe:1')
    start = RATE // 2 * 8
    clip = pcm[start:start + SECONDS * RATE * 8]
    if len(clip) != SECONDS * RATE * 8:
        raise ValueError(f'Short decode for {path.name}')
    # Pack each decoded variant the same way, preserving headroom above 0 dBFS.
    packed = subprocess.run([
        'ffmpeg', '-nostdin', '-v', 'error', '-f', 'f32le', '-ar', str(RATE), '-ac', '2',
        '-i', 'pipe:0', '-af', 'volume=0.25', '-c:a', 'flac', '-sample_fmt', 's32',
        '-bits_per_raw_sample', '24', '-f', 'flac', 'pipe:1'
    ], input=clip, stdout=subprocess.PIPE, check=True, timeout=60).stdout
    return base64.b64encode(packed).decode('ascii')


def tracks(database, count, seed):
    albums = collections.defaultdict(list)
    db = sqlite3.connect(database.resolve().as_uri() + '?mode=ro', uri=True)
    try:
        for path, raw in db.execute("""SELECT path,tags FROM files WHERE available
            AND json_extract(tags,'$.format')='flac'
            AND json_extract(tags,'$.duration')>70 ORDER BY path"""):
            tags = json.loads(raw)
            if Path(path).is_file():
                albums[(tags.get('genre'), tags.get('album'))].append((Path(path), tags))
    finally:
        db.close()
    if not albums:
        raise SystemExit('No readable FLAC tracks over 70 seconds')
    rng = random.Random(seed)
    # Cover different genres first, then fill the batch from remaining albums.
    order = rng.sample(list(albums), len(albums))
    first = {}
    for key in order:
        first.setdefault(key[0], key)
    chosen = list(first.values()) + [key for key in order if key not in first.values()]
    return [rng.choice(albums[key]) for key in chosen[:count]]


def generate(database, output, count, seed):
    selection = tracks(database, count, seed)
    output.mkdir(parents=True, exist_ok=False)
    report = dict(rate=RATE, seconds=SECONDS, seed=seed, tracks=[],
                  ffmpeg=subprocess.check_output(['ffmpeg', '-version'], text=True).splitlines()[0])
    rng = random.Random(seed)
    for i, (path, tags) in enumerate(selection):
        duration = tags['duration']
        offset = round(duration * .4, 3)
        row = dict(title=f"{tags.get('artist')} — {tags.get('title')}", offset=offset + .5,
                   duration=duration, original=path.stat().st_size, profiles={})
        with tempfile.TemporaryDirectory() as work:
            source = sample(path, offset, Path(work))
            def write_clip(name, file):
                (output / f'{i}-{name}.js').write_text(f'clip({i},"{name}","{decoded(file)}")')
            write_clip('FLAC', source)
            for codec, rate, fmt in rng.sample(CANDIDATES, len(CANDIDATES)):
                name = NAMES[codec] + str(rate)
                target = Path(work) / name
                start = time.monotonic()
                run('-i', source, '-map_metadata', '-1', '-c:a', codec, '-b:a', f'{rate}k',
                    '-f', fmt, *(['-movflags', '+faststart'] if fmt == 'ipod' else []), target)
                row['profiles'][name] = dict(ms=round(1000 * (time.monotonic() - start)),
                                             bytes=target.stat().st_size, seconds=SECONDS + 1)
                write_clip(name, target)
        report['tracks'].append(row)
        print(f'{i+1}/{len(selection)}', flush=True)
    raw = json.dumps(report, ensure_ascii=False, indent=2)
    (output / 'results.json').write_text(raw)
    html = Path(__file__).with_name('codec_lab.html').read_text()
    (output / 'index.html').write_text(html.replace('/*REPORT*/', raw.replace('<', r'\u003c')))
    print((output / 'index.html').resolve())


if __name__ == '__main__':
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('database', type=Path, nargs='?', default=Path('data/sideb.db'))
    parser.add_argument('--output', type=Path, default=Path('data/codec-lab-30'))
    parser.add_argument('--count', type=int, default=4)
    parser.add_argument('--seed', type=int, default=437)
    args = parser.parse_args()
    if args.count < 1:
        parser.error('count must be positive')
    generate(args.database, args.output, args.count, args.seed)
