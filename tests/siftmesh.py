"""Loopback SiftMesh publisher, disposable SideB catalog, browser and API regression."""
import hashlib
import json
import os
from pathlib import Path
import secrets
import sqlite3
import struct
import subprocess
import tempfile
import time

root = Path(__file__).resolve().parents[1]
node = os.environ.get("SIDEB_SIFTMESH_BIN") or root.parent / "SiftMesh/target/debug/siftmesh-node"
mbid = "55555555-9999-4444-8888-222222222222"
space = "clap-music-3windows-v1"
with tempfile.TemporaryDirectory() as temp:
    directory = Path(temp)
    music = directory / "music"
    music.mkdir()
    for i, name in enumerate(("Севир", "Север")):
        subprocess.run(["ffmpeg","-v","error","-f","lavfi","-i","anullsrc","-t","10",
                        "-metadata","musicbrainz_trackid="+mbid,"-metadata","album=Коллекция",
                        "-metadata","artist=Берег","-metadata","title="+name,str(music/f"{i}.flac")],check=True)
    ids = {who: subprocess.check_output([node,"keygen",directory/f"{who}.key"],text=True).strip()
           for who in ("writer","reader")}
    schema = directory/"schema.json"
    schema.write_text(json.dumps(dict(collection="music.recording",version=1,
                                     fields={"artist":"text","title":"text"},spaces={space:512})))
    config = dict(listen="/ip4/127.0.0.1/tcp/0",members=list(ids.values()),writer=ids["writer"],
                  bootstrap=[],holds=[0,1],parts=2,copies=1)
    writer = directory/"writer.json"
    writer.write_text(json.dumps(config))
    with subprocess.Popen([node,"run",directory/"writer.key",directory/"index.db",schema,writer],
                           stdin=subprocess.PIPE,stdout=subprocess.PIPE,text=True) as publisher:
        address = json.loads(publisher.stdout.readline())["address"]
        (directory/"config.json").write_text(json.dumps(dict(config,bootstrap=[address],holds=[])))
        doc = dict(id="net-recording",op="put",revision=1,fields=dict(title="Север",artist="Маяк"),
                   vectors={space:[1]+[0]*511},
                   recording=dict(duration_ms=10000,external_ids=dict(musicbrainz=mbid)))
        print(json.dumps(dict(op="publish",changes=[doc])),file=publisher.stdin,flush=True)
        assert json.loads(publisher.stdout.readline())["replicated"]
        env = dict(os.environ,SIDEB_PASSWORD=secrets.token_urlsafe(),SIDEB_BIND="127.0.0.1:0",
                   SIDEB_MUSIC=str(music),SIDEB_DATA=temp,SIDEB_SIFTMESH_BIN=str(node),
                   SIDEB_SIFTMESH_DIR=temp,SIDEB_DOWNLOADS=str(directory/"downloads"))
        proc = subprocess.Popen(["target/debug/sideb"],cwd=root,env=env,stdout=subprocess.PIPE,text=True)
        try:
            env["SIDEB_TEST_URL"] = proc.stdout.readline().strip().split()[1]
            with sqlite3.connect(directory/"sideb.db") as db:
                for _ in range(100):
                    rows = db.execute("select id,stamp from files").fetchall()
                    if len(rows)==2:
                        break
                    time.sleep(.1)
            assert len(rows)==2
            cache=directory/"features-v1-clap"
            cache.mkdir()
            header=b"{'descr': '<f4', 'fortran_order': False, 'shape': (3, 512), }".ljust(117)+b"\n"
            for key, stamp in rows:
                name=hashlib.sha256(f"{key}:{stamp}".encode()).hexdigest()+".npy"
                (cache/name).write_bytes(b"\x93NUMPY\x01\x00"+struct.pack("<H",len(header))+header+
                                         struct.pack("<512f",1,*([0]*511))*3)
            subprocess.run(["node","web/siftmesh-smoke.mjs"],cwd=root,env=env,check=True)
        finally:
            proc.terminate()
            proc.wait()
