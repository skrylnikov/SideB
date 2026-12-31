"""Offline catalog integration test with cached MusicBrainz fixtures."""
import json
import os
import secrets
import sqlite3
import subprocess
import tempfile
import time
import urllib.request
import uuid
from pathlib import Path


def check(root, fallback=False, mesh=None):
    music = root / 'music'
    music.mkdir()
    for i in [1, 2]:
        subprocess.run(['ffmpeg', '-v', 'error', '-f', 'lavfi', '-i', 'anullsrc',
                        '-t', '6', '-metadata', 'artist=Test', '-metadata', 'album=Silence',
                        '-metadata', f'track={i}', '-metadata', f'title=Song {i}',
                        str(music / f'{i}.mp3')], check=True)
    subprocess.run(['ffmpeg', '-v', 'error', '-f', 'lavfi', '-i', 'color=blue:s=800x800',
                    '-frames:v', '1', str(music / 'cover.jpg')], check=True)
    pwd = secrets.token_hex(18)
    env = dict(os.environ, SIDEB_PASSWORD=pwd, SIDEB_MUSIC=str(music),
               SIDEB_DATA=str(root), SIDEB_DOWNLOADS=str(root / 'downloads'),
               SIDEB_BIND='127.0.0.1:0')
    if mesh:
        env.update(SIDEB_SIFTMESH_PEERS=mesh["peers"],
                   SIDEB_SIFTMESH_BIN=mesh["node"])
        for name in ("SIDEB_LIBRARIES", "SIDEB_WORK", "LASTFM_API_KEY"):
            env.pop(name, None)
    with subprocess.Popen(['target/debug/sideb'], env=env, stdout=subprocess.PIPE, text=True) as server:
        try:
            base = server.stdout.readline().strip().split()[1] + '/api/'
            client = urllib.request.build_opener(urllib.request.ProxyHandler({}), urllib.request.HTTPCookieProcessor())

            def api(path, body=None):
                req = urllib.request.Request(base + path, None if body is None else json.dumps(body).encode(),
                                             {'Content-Type': 'application/json', 'x-sideb': '1'})
                result = client.open(req, timeout=5).read()
                return json.loads(result) if result else None

            api('login', pwd)
            for _ in range(60):
                response = api('tracks')
                if response['scan'] != 'running':
                    break
                time.sleep(.2)
            files = response['tracks']
            assert len(files) == 2 and all(t['cover'] for t in files)
            art = client.open(base + 'tracks/' + files[0]['id'] + '/cover').read()
            assert art == (music / 'cover.jpg').read_bytes()
            for size, width in [(128, 128), (640, 640), (1000, 800)]:
                url = base + 'tracks/' + files[0]['id'] + f'/cover?size={size}'
                png = client.open(url).read()
                assert png.startswith(b'\x89PNG') and int.from_bytes(png[16:20], 'big') == width
                req = urllib.request.Request(url, headers={'Accept': 'image/jxl'})
                assert client.open(req).read().startswith(b'\xff\x0a')
            assert len(list((root / 'cache').glob('cover-*.jxl'))) == 3
            try:
                client.open(base + 'tracks/' + files[1]['id'] + '/cover?size=4096')
                raise AssertionError('unbounded cover size accepted')
            except urllib.error.HTTPError as error:
                assert error.code == 400

            release = str(uuid.uuid4())
            edition = dict(album='Silence', albumArtist='Test', country='', date='2026',
                           label='', count=2, albumArtistIds=str(uuid.uuid4()),
                           releaseGroup=str(uuid.uuid4()), release=release, tracks=[])
            for i in [1, 2]:
                edition['tracks'].append(dict(title=f'Song {i}', artist='Test',
                    artistIds=edition['albumArtistIds'], recording=str(uuid.uuid4()),
                    disc='1', track=str(i), seconds=6))
            with sqlite3.connect(root / 'sideb.db') as db:
                if mesh:
                    release = mesh["release"]
                    state = api("siftmesh/community")
                    api("siftmesh/community", dict(revision=state["revision"], receive=True))
                    db.executemany("INSERT INTO metadata_backoff VALUES(?,unixepoch()+300)",
                                   [("musicbrainz",), ("deezer",), ("itunes",)])
                elif fallback:
                    release = 'deezer:111'
                    edition.update(release=release, releaseGroup='', albumArtistIds='deezer:8')
                    for i,t in enumerate(edition['tracks']):
                        t.update(artistIds='deezer:8',recording=f'deezer:{100+i}')
                    db.execute("INSERT INTO metadata_backoff VALUES('musicbrainz',unixepoch()+300)")
                    db.executemany('INSERT INTO provider_cache(provider,query,response) VALUES(?,?,?)', [
                        ('deezer:releases', '["Test","Silence"]', json.dumps([{**edition,'tracks':[]}])),
                        ('deezer:release', release, json.dumps([edition]))])
                else:
                    db.executemany('INSERT INTO provider_cache(provider,query,response) VALUES(?,?,?)', [
                    ('releases', 'artist:"Test" AND release:"Silence"', json.dumps([edition])),
                    ('release', release, json.dumps([edition]))])
            assert not api('enrichment')['enabled']
            api('enrichment', {'enabled': True})
            for _ in range(60):
                files = api('tracks')['tracks']
                if all(t['source'] == 'auto' for t in files):
                    break
                time.sleep(.2)
            assert all(t['release'] == release and t['check'] == 'matched' for t in files), files
            api('enrichment/undo', dict(release=release, revisions=[t['revision'] for t in files]))
            assert all(t['source']=='manual' and not t['release'] for t in api('tracks')['tracks'])
            print('Folder art, auto-match and album rollback OK')
        finally:
            server.terminate()


if __name__ == '__main__':
    with tempfile.TemporaryDirectory() as tmp:
        check(Path(tmp))
    with tempfile.TemporaryDirectory() as tmp:
        check(Path(tmp), fallback=True)
