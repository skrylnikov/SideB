"""Publish the local catalog and serve read-only searches from SideB. No audio or file paths."""
import hashlib
import json
import math
from pathlib import Path
import re
import sqlite3
import struct
import os
import subprocess
import socketserver
import time
import uuid
from contextlib import closing

DATA = Path(os.getenv('MESH_DATA','/data'))
ROOT = Path(os.getenv('MESH_ROOT','/mesh'))
KEY = os.getenv('MESH_KEY','/key/writer.key')
PREFIX = os.getenv('MESH_SOURCE','nas')
assert PREFIX in ('nas','mac')
STATE = Path(os.getenv('MESH_STATE','/state'))/'published-v3.json'
SOCKET = Path(os.getenv('SIDEB_MESH_SOCKET','/ipc/mesh.sock'))
SPACE = 'clap-music-3windows-v1'


def clap(key, stamp):
    name = hashlib.sha256(f'{key}:{stamp}'.encode()).hexdigest()
    path = (DATA/'features-v1-clap') / (name+'.npy')
    if not path.is_file() or path.stat().st_size > 8192:
        return
    b = path.read_bytes()
    if not b.startswith(b'\x93NUMPY\x01\x00') or len(b) < 10:
        return
    offset = 10 + int.from_bytes(b[8:10], 'little')
    if not all(token in b[10:offset] for token in (b"'<f4'", b"(3, 512)", b"'fortran_order': False")):
        return
    if len(b) != offset + 6144:
        return
    mean = [0.] * 512
    for v in struct.iter_unpack('<512f', b[offset:]):
        norm = math.hypot(*v)
        if not math.isfinite(norm) or not norm:
            return
        mean = [s + x/norm/3 for s, x in zip(mean, v)]
    return mean if any(mean) else None


def evidence(meta, frames):
    ms = round(1000 * (meta.get('duration') or 0))
    if ms <= 0:
        return
    r = dict(duration_ms=ms)
    rid = meta.get('recording', '')
    match = re.fullmatch(r'(deezer|itunes):([1-9][0-9]{0,19})', rid)
    if match and int(match[2]) < 2**64:
        r['external_ids'] = {match[1]: match[2]}
    elif len(rid) == 36:
        try:
            key = uuid.UUID(rid)
            if key.int and str(key) == rid.lower():
                r['external_ids'] = {'musicbrainz': str(key)}
        except ValueError:
            pass
    if frames and ms >= 110000:
        r['chromaprint_v2'] = json.loads(frames)
    if len(r) == 1:
        return
    words = set(re.findall(r'[^\W_]+', meta.get('title','').lower()))
    markers = words.intersection('live remix edit instrumental demo acoustic remaster remastered концерт концертная ремикс акустика демо'.split())
    if markers:
        r['version'] = ' '.join(sorted(markers))
    return r


def documents():
    with closing(sqlite3.connect((DATA/'sideb.db').as_uri()+'?mode=ro', uri=True)) as db:
        offers = {}
        for file_id,stamp,variants in db.execute("""
            SELECT v.track,v.stamp,v.variants FROM album_variants v
            JOIN album_seeds s ON s.hash=v.hash WHERE s.ready=1
        """):
            offers[file_id,stamp] = variants
        rows = db.execute("""
            SELECT f.id,f.stamp,f.metadata,p.frames FROM catalog_files f
            LEFT JOIN mesh_prints p ON f.id=p.file_id AND f.stamp=p.stamp
            WHERE ? = 'mac' OR f.path GLOB '/nas/Media/Music/*'
            """,(PREFIX,)).fetchall()
    for key, stamp, raw, frames in rows:
        meta = json.loads(raw)
        fields = {k: meta[k][:512] for k in ('artist','album','title') if meta.get(k)}
        fields['available_to']=[PREFIX]
        if (key,stamp) in offers:
            fields['published']=1
            fields['variants']=offers[(key,stamp)]
            fields['available_to']=['mac','nas']
        year = meta.get('date', '')[:4]
        if re.fullmatch('[0-9]{4}', year):
            fields['year'] = int(year)
        genres = sorted({s.strip().casefold() for s in re.split(r'[/;&]',meta.get('genre','')) if s.strip()})
        if genres:
            fields['genres'] = genres
        doc = dict(op='put', id=PREFIX+'-'+hashlib.sha256(key.encode()).hexdigest()[:32], fields=fields)
        fields['recording_key'] = doc['id']
        if vector := clap(key, stamp):
            doc['vectors'] = {SPACE: vector}
        if rec := evidence(meta, frames):
            doc['recording'] = rec
        yield doc


def sync(proc):
    previous = json.loads(STATE.read_text()) if STATE.exists() else {}
    current = {}
    changes = []
    vectors = prints = 0
    for doc in documents():
        key = doc['id']
        vectors += int('vectors' in doc)
        prints += int('chromaprint_v2' in doc.get('recording', {}))
        digest = hashlib.sha256(json.dumps(doc, sort_keys=True).encode()).hexdigest()
        current[key] = digest
        if previous.get(key) != digest:
            changes.append(doc)
    changes += [dict(op='delete', id=k) for k in previous.keys() - current.keys()]
    if changes:
        revision = time.time_ns()
        for change in changes:
            change['revision'] = revision
        print(json.dumps(dict(op='publish', changes=changes)), file=proc.stdin, flush=True)
        result = json.loads(proc.stdout.readline())
        if 'error' in result or result.get('changed') != len(changes):
            raise RuntimeError(result.get('error', 'unexpected publication count'))
        tmp = STATE.with_suffix('.tmp')
        tmp.write_text(json.dumps(current))
        tmp.replace(STATE)
    print('published', len(current), 'changed', len(changes), 'CLAP', vectors, 'prints', prints)


def command(proc, request):
    print(json.dumps(request),file=proc.stdin,flush=True)
    return json.loads(proc.stdout.readline())


class Reader(socketserver.StreamRequestHandler):
    timeout = 5

    def handle(self):
        try:
            request = json.loads(self.rfile.readline(65536))
            if not isinstance(request,dict) or request.get('op') not in ('topology','search','identify'):
                return
            local_hash=request.pop('local_hash',None)
            local_id=PREFIX+'-'+local_hash if local_hash else None
            if request['op']=='identify' and local_id:
                request['exclude']=local_id
            if request['op']=='search' and local_id:
                request['query']['limit']+=1
            if request['op']=='search':
                request['recordings']=True
            reply = command(self.server.node, request)
            grouped = [h for h in reply.get("hits", []) if len(h.get("recording_ids", [])) > 1]
            if grouped:
                raw = command(self.server.node, dict(request, recordings=False))
                by_id = {h["id"]: h["fields"] for h in raw.get("hits", [])}
                for hit in grouped:
                    hit["alternatives"] = [by_id[i] for i in hit["recording_ids"]
                                           if i != hit["id"] and i in by_id and 'variants' in by_id[i]]
            if local_id and 'hits' in reply:
                reply['hits']=[hit for hit in reply['hits'] if local_id not in hit.get('recording_ids',[hit['id']])][:request['query']['limit']-1]
            reply['names'] = self.server.names
            if request['op']=='topology':
                reply['seeds'] = self.server.seeds
            self.wfile.write(json.dumps(reply).encode()+b'\n')
        except (ValueError,OSError):
            return


def serve(node):
    cfg=json.loads((ROOT/'config.json').read_text())
    SOCKET.unlink(missing_ok=True)
    with socketserver.UnixStreamServer(str(SOCKET), Reader) as server:
        server.node=node
        server.names=dict(zip(cfg['writers'],['Synology','Mac'],strict=True))
        server.seeds=[dict(id=a.split('/')[-1],host=a.split('/')[2]) for a in cfg['relays']]
        server.timeout=1
        due=0
        while node.poll() is None:
            if time.monotonic()>=due:
                try:
                    sync(node)
                    command(node,dict(op='topology'))
                except sqlite3.OperationalError as e:
                    print('waiting for catalog', e)
                due=time.monotonic()+45
            server.handle_request()
        raise RuntimeError('publisher stopped')


if __name__ == '__main__':
    os.umask(0o077)
    with subprocess.Popen([os.environ['SIFTMESH_NODE'],'run',KEY,STATE.parent/'node-v3.db',
                           Path(__file__).with_name('schema.json'), ROOT/'config.json'],
                          stdin=subprocess.PIPE,stdout=subprocess.PIPE,text=True) as proc:
        if not json.loads(proc.stdout.readline()).get('ready'):
            raise RuntimeError('publisher not ready')
        serve(proc)
