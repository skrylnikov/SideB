"""Loopback only. No provider credentials or existing catalog required."""
import json
import os
from pathlib import Path
import sqlite3
import subprocess
import sys
import tempfile
import time
import uuid

root = Path(__file__).resolve().parents[1]
sys.path.insert(0, str(root.parent / "SiftMesh/lab"))
sys.path.insert(0, str(root / "tests"))
from enrichment import check
from community_direct import holder, stop
from mesh_smoke import NODE, receive
from wan_smoke import port


def run(folder, processes):
    def identity(name):
        key = folder / name
        peer = subprocess.check_output([NODE, "keygen", key], text=True).strip()
        return key, f"/ip4/127.0.0.1/tcp/{port()}/p2p/{peer}"

    _, offline = identity("offline")
    addresses = []
    for i in range(2):
        p = port()
        proc = holder(folder / str(i), [offline], listen_port=p)
        processes.append(proc)
        addresses.append(f"/ip4/127.0.0.1/tcp/{p}/p2p/{receive(proc)['peer']}")

    query = dict(artist="Test", album="Silence", count=2)
    edition = dict(albumArtistIds="", releaseGroup="", albumArtist=query["artist"], album=query["album"], count=2,
                   release=str(uuid.uuid4()), date="2001", label="", country="",
                   tracks=[dict(artistIds="", artist="Test", title=f"Song {i}", recording=str(uuid.uuid4()),
                                disc="1", track=str(i), seconds=6) for i in (1, 2)])
    bridges = []
    for i in range(2):
        key, addr = identity(f"bridge{i}")
        catalog = folder / f"{i}.json"
        catalog.write_text(json.dumps([edition if i else dict(edition, album="Different", release=str(uuid.uuid4()))]))
        env = dict(os.environ, BRIDGE_CATALOG=str(catalog),
                   SIFTMESH_DIRECT_LISTEN="127.0.0.1:" + addr.split("/")[4])
        for variable in ("BRIDGE_CONTACT","BRIDGE_DB","BRIDGE_PROVIDERS"):
            env.pop(variable,None)
        proc = subprocess.Popen([root / "target/debug/siftmesh-bridge", key, *addresses],
                                env=env, stdout=subprocess.PIPE, text=True)
        processes.append(proc)
        bridges.append(receive(proc)["address"])

    def lookup(data, peers, blocked=None, fail=False, retry=False):
        env = dict(os.environ, SIFTMESH_EDITION_POLICIES=json.dumps({blocked:"blocked"} if blocked else {}))
        for _ in range(25 if retry else 1):
            result = subprocess.run([NODE, "community-edition", *peers], text=True,
                                input=json.dumps(data), capture_output=True, timeout=20,
                                    env=env)
            if result.returncode == 0 or not retry:
                break
            time.sleep(.2)
        if fail:
            assert result.returncode, result.stdout
            return
        assert result.returncode == 0, result.stderr
        row = json.loads(result.stdout)
        assert row["edition"]["tracks"][1]["recording"] == edition["tracks"][1]["recording"]
        assert row["author"] == bridges[1].split("/")[-1]
        return row

    # An ID hit alone cannot authorize an automatic album match.
    assert lookup(dict(release=edition["release"]), addresses[:1], retry=True)["bridge"]
    assert lookup(query, addresses)["bridge"]
    for i in range(2):
        with sqlite3.connect(folder / str(i) / "replicas.db") as db:
            for _ in range(60):
                if db.execute("SELECT count(*) FROM editions WHERE album != '' ").fetchone()[0]:
                    break
                time.sleep(.1)
            else:
                raise AssertionError(f"missing replica {i}")
            assert db.execute("SELECT bytes FROM edition_usage").fetchone() == db.execute(
                "SELECT sum(length(CAST(body AS BLOB))) FROM editions").fetchone()
    assert not lookup(query, addresses)["bridge"]
    lookup(query, addresses, blocked=bridges[1].split("/")[-1], fail=True)
    for proc in processes:
        stop(proc)
    # Restart every holder without a live bridge announcement or a client address book.
    for i, addr in enumerate(addresses):
        proc = holder(folder / str(i), [offline], listen_port=int(addr.split("/")[4]))
        processes.append(proc)
        assert receive(proc)["peer"] == addr.split("/")[-1]
    for addr in addresses:
        assert not lookup(query, [addr])["bridge"]
        assert not lookup(dict(release=edition["release"]), [addr])["bridge"]
    with tempfile.TemporaryDirectory() as tmp:
        check(Path(tmp), mesh=dict(peers=" ".join(addresses),
                                   node=str(NODE), release=edition["release"]))
    stop(processes[-1])
    with sqlite3.connect(folder / "0/replicas.db") as db:
        db.execute("UPDATE editions SET body=replace(body,'Song 2','Fake 2')")
    lookup(query, [addresses[0]], fail=True)
    print("OK: automatic discovery, two replicas after cold restart, blocking and tampering")


if __name__ == "__main__":
    processes = []
    with tempfile.TemporaryDirectory() as tmp:
        try:
            run(Path(tmp), processes)
        finally:
            for process in processes:
                stop(process)
