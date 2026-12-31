"""Build the owner's listening lab from the local catalog. Run from SideB root."""
import argparse
import hashlib
import json
import sqlite3
import subprocess
import tempfile
import time
from contextlib import closing
from pathlib import Path

import numpy as np
from compare_audio import clip, distances, spectrum, standardize, unit


def clap_encoder(folder):
    import torch
    from transformers import ClapModel, ClapFeatureExtractor
    weights = folder / 'pytorch_model.bin'
    with weights.open('rb') as f:
        digest = hashlib.file_digest(f, 'sha256').hexdigest()
    if digest != '5c289311f4a030d768af7ffbfdecd01b008aa64824211899a4e59f4f9d154fd1':
        raise ValueError('Expected laion/larger_clap_music checkpoint')
    torch.set_num_threads(4)
    model = ClapModel.from_pretrained(folder, local_files_only=True, weights_only=True).eval()
    device = 'mps' if torch.backends.mps.is_available() else 'cpu'
    model.to(device)
    extractor = ClapFeatureExtractor.from_pretrained(folder, local_files_only=True)

    @torch.inference_mode()
    def encode(chunks):
        batch = extractor(chunks, sampling_rate=48000, return_tensors='pt')
        return model.get_audio_features(**batch.to(device)).cpu().numpy()
    return encode


def publish(path, value):
    with tempfile.NamedTemporaryFile(dir=path.parent, delete=False) as tmp:
        tmp.write(json.dumps(value, separators=(',', ':')).encode())
    Path(tmp.name).replace(path)


def catalog(root):
    uri = (root / 'sideb.db').resolve().as_uri() + '?mode=ro'
    with closing(sqlite3.connect(uri, uri=True)) as db:
        return db.execute("""SELECT id, stamp, path, json_extract(tags,'$.duration')
          FROM files WHERE available=1 AND json_extract(tags,'$.duration')>=36
          ORDER BY id""").fetchall()


def extract(root, rows, name, rate, model=None):
    cache = root / ('features-v1-' + name)
    cache.mkdir(exist_ok=True)
    results = {}
    failed = 0
    encoder = None
    for i, (key, stamp, path, seconds) in enumerate(rows):
        if i % 5 == 0:
            publish(root / 'lab-status.json', dict(stage=name, done=i, total=len(rows)))
        dest = cache / (hashlib.sha256((key+':'+stamp).encode()).hexdigest()+'.npy')
        if dest.exists():
            try:
                features = np.load(dest, allow_pickle=False)
                if features.shape == (3, 512 if name=='clap' else 96) and np.isfinite(features).all():
                    results[key] = features
                    continue
            except (OSError, EOFError, ValueError):
                pass
        if name == 'clap' and not model:
            continue
        if name == 'clap' and encoder is None:
            try:
                encoder = clap_encoder(model)
            except (ImportError, OSError, RuntimeError, ValueError) as error:
                print('CLAP unavailable:', error, flush=True)
                model = None
                failed += 1
                continue
        try:
            offset = 0
            source = Path(path)
            if "-cue-" in stamp and source.name.startswith(".sideb-cue-"):
                offset = int(source.stem.split("-")[-2]) / 1_000_000
                path = source.parent
            if Path(path).resolve() != Path(path):
                raise ValueError('File changed')
            chunks = [clip(path, offset+seconds*f-5, rate) for f in (.2, .5, .8)]
            if any(len(x) != rate*10 for x in chunks):
                raise ValueError('Short read')
            features = encoder(chunks) if encoder else np.array([spectrum(x) for x in chunks])
            if not np.isfinite(features).all():
                raise ValueError('Invalid features')
            with tempfile.NamedTemporaryFile(dir=cache, delete=False) as out:
                np.save(out, features)
            Path(out.name).replace(dest)
            results[key] = features
        except (subprocess.SubprocessError, OSError, ValueError):
            failed += 1
    return results, failed


def rank(ids, data, dsp):
    ranking = [[] for _ in ids]
    known = [i for i, key in enumerate(ids) if key in data]
    if len(known) < 2:
        return ranking
    x = np.stack([data[ids[i]] for i in known])
    means = (standardize(x) if dsp else unit(x)).mean(1)
    limit = min(120, len(known)-1)
    for start in range(0, len(known), 128):
        d = distances(means[start:start+128], means)
        for i, row in enumerate(d, start):
            row[i] = np.inf
            top = np.argpartition(row, limit)[:limit]
            ranking[known[i]] = [known[j] for j in top[row[top].argsort()]]
    return ranking


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument('--data', type=Path, default=Path('data'))
    parser.add_argument('--clap', type=Path, help='local laion/larger_clap_music directory')
    parser.add_argument('--auto', action='store_true')
    args = parser.parse_args()
    root = args.data
    rows = catalog(root)
    if args.auto and not args.clap and (root/'clap/pytorch_model.bin').exists():
        args.clap = root/'clap'
    key = hashlib.sha256(json.dumps([2, str(args.clap), [(r[0],r[1]) for r in rows]]).encode()).hexdigest()
    status = root/'lab-status.json'
    if args.auto and status.exists() and (root/'lab.json').exists():
        previous = json.loads(status.read_text())
        if previous.get('key') == key and previous.get('stage')=='ready':
            return
    dsp, failures = extract(root, rows, 'dsp', 16000)
    clap = {}
    if args.clap or (root/'features-v1-clap').is_dir():
        clap, errors = extract(root, rows, 'clap', 48000, args.clap)
        failures += errors
    if catalog(root) != rows:
        raise SystemExit('Catalog changed during analysis')
    ids = list(dsp)
    if rows and not ids:
        raise SystemExit('No readable files')
    rankings = {'DSP': rank(ids, dsp, True)}
    if clap:
        rankings['CLAP Music'] = rank(ids, clap, False)
    revision = time.time_ns()
    if catalog(root) != rows:
        raise SystemExit('Catalog changed during ranking')
    if args.clap and ids and not clap and failures:
        # Keep the new DSP results available even without a working encoder.
        print('No CLAP features available', flush=True)
    publish(root/'lab.json', dict(ids=ids, rankings=rankings, revision=str(revision)))
    result = dict(stage='partial' if failures else 'ready', key=key, total=len(rows),
                  done=len(ids), clap=len(clap.keys() & dsp.keys()), failures=failures)
    publish(status, result)
    print(json.dumps(result), flush=True)
    if failures:
        raise SystemExit(3)


if __name__ == '__main__':
    main()
