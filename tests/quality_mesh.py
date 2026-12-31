"""Loopback SiftMesh v3 publisher and reader with synthetic offers."""
import importlib.util
import json
import os
from pathlib import Path
import sqlite3
import subprocess
import tempfile
import time

root = Path(__file__).resolve().parents[1]
node = os.environ.get('SIDEB_SIFTMESH_BIN') or root.parent/'SiftMesh/target/release/siftmesh-node'
spec = importlib.util.spec_from_file_location('publish', root/'deploy/homelab/publish.py')
pub = importlib.util.module_from_spec(spec)
spec.loader.exec_module(pub)
schema = root/'deploy/homelab/schema.json'
with tempfile.TemporaryDirectory() as tmp:
    directory = Path(tmp)
    pub.DATA = directory
    pub.STATE = directory/'published-v3.json'
    pub.PREFIX = 'mac'
    db = sqlite3.connect(directory/'sideb.db')
    db.executescript((root/'src/schema.sql').read_text())
    key = 'a'*64
    variants = [dict(hash=key,index=i,rate=k,original=k==0,format='opus' if k else 'flac',
                     bytes=500000+i) for i,k in enumerate([160,64,0])]
    db.execute("INSERT INTO files VALUES('file','/private/fixture.flac','stamp',?,1)",
               (json.dumps(dict(title='Test',artist='Fixture',album='Demo',duration=140)),))
    db.execute("INSERT INTO album_seeds VALUES(?, '[]', 1)",(key,))
    db.execute("INSERT INTO album_variants VALUES(?,'file','stamp',?)",(key,json.dumps(variants)))
    db.commit()
    doc, = pub.documents()
    assert '/private/' not in json.dumps(doc)
    ids = {who: subprocess.check_output([node,'keygen',directory/f'{who}.key'],text=True).strip()
           for who in ('writer','reader')}
    config = dict(listen='/ip4/127.0.0.1/tcp/0',members=list(ids.values()),writer=ids['writer'],
                  bootstrap=[],holds=[0,1],parts=2,copies=1)
    cfg = directory/'writer.json'
    cfg.write_text(json.dumps(config))
    def launch(role, path):
        return subprocess.Popen([node,role,directory/('writer.key' if role=='run' else 'reader.key'),
                                 ':memory:',schema,path],stdin=subprocess.PIPE,stdout=subprocess.PIPE,text=True)
    with launch('run',cfg) as writer:
        address = json.loads(writer.stdout.readline())['address']
        pub.sync(writer)
        reader_cfg = directory/'reader.json'
        reader_cfg.write_text(json.dumps(dict(config,bootstrap=[address],holds=[])))
        query=dict(op='search',query=dict(limit=1,filters=[
            dict(op='eq',field='recording_key',value=doc['id']),
            dict(op='eq',field='published',value=1),
            dict(op='contains',field='available_to',value='nas')]))
        with launch('reader',reader_cfg) as reader:
            assert json.loads(reader.stdout.readline())['ready']
            for _ in range(15):
                reply=pub.command(reader,query)
                if reply.get('hits'):break
                time.sleep(.25)
            assert json.loads(reply['hits'][0]['fields']['variants'])==variants,reply
            db.execute("UPDATE album_seeds SET ready=0")
            db.commit()
            pub.sync(writer)
            assert not pub.command(writer,query)['hits']
            print("v3 offers and withdrawal OK")
