"""One holder at publication, two after restart. Never contact an external service."""
from smoke import NODE, holder, port, receive, root, stop
import json
import os
from pathlib import Path
import sqlite3
import subprocess
import tempfile
import time
import uuid

binary = root / "target/debug/siftmesh-bridge"


def run(folder, children):
    db = folder / "catalog.db"
    key = folder / "bridge.key"
    author = subprocess.check_output([binary, "keygen", key], text=True).strip()
    offline = f"/ip4/127.0.0.1/tcp/{port()}/p2p/{author}"
    addresses = []

    def add_holder():
        index = len(addresses)
        listen = port()
        proc = holder(folder / str(index), [offline], listen_port=listen)
        children.append(proc)
        addresses.append(f"/ip4/127.0.0.1/tcp/{listen}/p2p/{receive(proc)['peer']}")

    def start():
        env = dict(os.environ, BRIDGE_DB=str(db), SIFTMESH_DIRECT_LISTEN=f"127.0.0.1:{port()}")
        for variable in ("BRIDGE_CONTACT", "BRIDGE_CATALOG", "BRIDGE_PROVIDERS"):
            env.pop(variable, None)
        proc = subprocess.Popen([binary, key, *addresses], stdout=subprocess.PIPE, text=True, env=env)
        children.append(proc)
        assert receive(proc)["peer"] == author
        return proc

    def load(rows, ok=True):
        result = subprocess.run([binary, "import", db], text=True, capture_output=True,
                                input="".join(json.dumps(row) + "\n" for row in rows))
        assert (result.returncode == 0) == ok, result.stderr

    records = []
    for name in ("deezer", "itunes", "lastfm"):
        album = name + " album"
        release = f"{name}:17" if name != "lastfm" else 'lastfm:["Test","lastfm album"]'
        recording = f"{name}:18" if name != "lastfm" else release + ":1"
        records.append(dict(release=release, album=album, albumArtist="Test", count=1,
                            date="", country="", label="", albumArtistIds="", releaseGroup="",
                            tracks=[dict(title="Song", artist="Test", disc="1", track="1",
                                         seconds=123.456, artistIds="", recording=recording)]))
    mbid = str(uuid.uuid4())
    raw = {"id": mbid, "title": "MB", "artist-credit": [{"name": "Test"}],
           "media": [{"position": 1, "tracks": [{"position": 1, "title": "Song", "length": 123456,
                      "recording": {"id": str(uuid.uuid4())}}]}]}
    load(records + [raw])
    load([{"delete": mbid}, {"release": "broken"}], False)
    with sqlite3.connect(db) as con:
        assert con.execute("SELECT count(*) FROM releases").fetchone()[0] == 4
    add_holder()
    bridge = start()
    for name, release in [(r["release"].split(":")[0], r["release"]) for r in records] + [("musicbrainz", mbid)]:
        for attempt in range(20):
            result = subprocess.run([NODE, "community-edition", *addresses], text=True, capture_output=True,
                                    input=json.dumps({"release": release}), timeout=14)
            if result.returncode == 0:
                break
            time.sleep(.2)
        assert result.returncode == 0, result.stderr
        row = json.loads(result.stdout)
        assert row["source"] == name and row["edition"]["release"] == release
    for _ in range(3):
        status = receive(children[0])
        if status["editions"] == 4:
            break
    assert status["editions"] == 4 and author in status["bridges"], status
    stop(bridge)
    queue = Path(str(key) + ".editions.db")
    with sqlite3.connect(queue) as con:
        assert con.execute("SELECT count(*) FROM queue WHERE copies<2").fetchone()[0] == 4
    add_holder()
    bridge = start()
    for _ in range(100):
        with sqlite3.connect(folder / "1/replicas.db") as con:
            if con.execute("SELECT count(*) FROM editions").fetchone()[0] == 4:
                break
        time.sleep(.1)
    else:
        raise AssertionError("missing publications after restart")
    stop(bridge)
    print("OK: JSONL rollback, four signed provider formats, persistent repair after restart")


if __name__ == "__main__":
    with tempfile.TemporaryDirectory() as directory:
        children = []
        try:
            run(Path(directory), children)
        finally:
            for process in children:
                stop(process)
