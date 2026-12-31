"""Authenticated API and browser test against disposable loopback seeds and data."""
import http.cookiejar
import json
import os
from pathlib import Path
import secrets
import shlex
import socket
import sqlite3
import subprocess
import tempfile
import time
import urllib.request
from urllib.error import HTTPError

root = Path(__file__).resolve().parents[1]
node = Path(os.environ.get("SIDEB_SIFTMESH_BIN", root.parent / "SiftMesh/target/debug/siftmesh-node")).resolve()


def port():
    with socket.socket() as sock:
        sock.bind(("127.0.0.1", 0))
        return sock.getsockname()[1]


def wait(check, timeout=30):
    end = time.monotonic() + timeout
    while time.monotonic() < end:
        if result := check():
            return result
        time.sleep(.25)
    raise RuntimeError("timeout waiting for " + check.__name__)


def run(tmp, processes):
    keys = [tmp / f"{n}.key" for n in range(2)]
    ids = [subprocess.check_output([node, "keygen", key], text=True).strip() for key in keys]
    addresses = []
    for i, key in enumerate(keys):
        addr = f"/ip4/127.0.0.1/tcp/{port()}"
        cfg = tmp / f"{i}.json"
        cfg.write_text(json.dumps(dict(listen=addr, public=addr, members=[], open_membership=True,
                                      community=dict(database=str(tmp/f"{i}.db"), seeds=ids, replicas=True))))
        proc = subprocess.Popen([node, "seed", key, cfg], stdout=subprocess.PIPE, text=True)
        processes.append(proc)
        addresses.append(json.loads(proc.stdout.readline())["address"])

    wrapper = tmp / "local-node"
    wrapper.write_text(f"""#!/bin/sh
set -eu
test -z "${{SIDEB_PASSWORD:-}}${{SIDEB_MESH_SOCKET:-}}${{SIDEB_MUSIC:-}}"
case "$1" in community-sync|community-search-sources) exec {shlex.quote(str(node))} "$@" {shlex.join(addresses)} ;; esac
if [ "$1" = duplicates ] || [ "$2" = "--check" ]; then exec {shlex.quote(str(node))} "$@"; fi
test "$1" = community-volunteer && test "$2" = --supervised || exit 1
echo $$ >> {shlex.quote(str(tmp/'workers'))}
exec {shlex.quote(str(node))} "$@" {shlex.join(addresses)}
""")
    wrapper.chmod(0o700)
    (tmp / "music").mkdir()
    env = dict(PATH=os.environ["PATH"], HOME=os.environ["HOME"], SIDEB_PASSWORD=secrets.token_urlsafe(),
               SIDEB_BIND="127.0.0.1:0", SIDEB_SIFTMESH_BIN=str(wrapper), SIDEB_DATA=str(tmp / "data"),
               SIDEB_MUSIC=str(tmp / "music"), SIDEB_DOWNLOADS=str(tmp / "downloads"), SIDEB_AUTO_INDEX="0")
    cache = tmp / "data/siftmesh-community/replicas.db"
    workers = tmp / "workers"

    def start():
        proc = subprocess.Popen([root / "target/debug/sideb"], cwd=root, env=env, stdout=subprocess.PIPE, text=True)
        processes.append(proc)
        base = proc.stdout.readline().strip().split()[1]
        env["SIDEB_TEST_URL"] = base
        client = urllib.request.build_opener(urllib.request.ProxyHandler({}),
                                            urllib.request.HTTPCookieProcessor(http.cookiejar.CookieJar()))

        def request(data=None, expected=200, header=True, path="siftmesh/volunteer"):
            req = urllib.request.Request(base + "/api/" + path,
                  data=json.dumps(data).encode() if data is not None else None,
                  headers={"Content-Type": "application/json", **({"x-sideb": "1"} if header else {})})
            try:
                with client.open(req, timeout=12) as res:
                    assert res.status == expected
                    if res.status == 200:
                        return json.load(res)
            except HTTPError as err:
                assert err.code == expected, err
        request(expected=401)
        request(env["SIDEB_PASSWORD"], 204, path="login")
        return proc, request

    app, api = start()
    status = api()
    assert not status["enabled"] and status["quota_mib"] == 16 and not workers.exists()
    change = dict(enabled=True, quota_mib=16, revision=0, consent=True)
    api(change, 403, header=False)
    api(dict(change, consent=False), 400)
    api(dict(change, quota_mib=1048577), 400)
    api(dict(change, quota_mib=0), 400)
    api(dict(change, revision=4), 409)
    api(dict(change, directory="/tmp"), 422)
    assert not cache.parent.exists() and not workers.exists()
    subprocess.run(["node", "web/volunteer-smoke.mjs"], env=env, cwd=root, check=True, timeout=85)
    assert api()["seeds"] == 2 and cache.exists()
    path = 'siftmesh/community'
    assert api(path=path)['mode']=='off'
    api(dict(text="Artist"),403,path=path+'/search')
    api(dict(mode="all",revision=0),400,path=path)
    api(dict(mode="all",consent=True,revision=1),409,path=path)
    db=tmp/'data/sideb.db'
    with sqlite3.connect(db) as conn:
        for i in range(2):
            conn.execute("INSERT INTO files(id,stamp,path,tags) VALUES (?,?,?,?)", (str(i),"fake",str(tmp/f"private-{i}"),json.dumps(dict(artist="Artist",title=f"Fixture{i}",album=f"Album{i}",albumArtist="Artist",date="2025",private="secret"))))
    key=api(path=path)['albums'][0][0]
    api(dict(mode="selected",receive=True,albums=[key],consent=True,revision=0),path=path)
    def report():
        return api(path=path)['report']
    wait(lambda: report().get("indexed")==1)
    result=api(dict(text="Fixture0"),path=path+"/search")
    assert len(result["hits"])==1 and "secret" not in str(result) and "private-" not in str(result)
    author=result["hits"][0]["author"]
    api(dict(author=author,policy="blocked"),path=path+"/trust")
    assert not api(dict(text="Fixture0"),path=path+"/search")["hits"]
    api(dict(author=author,policy="trusted"),path=path+"/trust")
    time.sleep(5)
    api(dict(mode="all",revision=1,consent=True),path=path)
    wait(lambda: report().get("indexed")==2)
    assert api(dict(text="Fixture1"),path=path+"/search")["hits"][0]["trusted"]
    assert api()["source"]["mode"]=="all" and api()["source"]["indexed"]==2
    assert (tmp/"data/community-author.id").read_text()==author
    foreign=dict(artist="Peer", title="RemoteTrack", album="Remote",year=2026)
    peer=subprocess.run([node,"community-publish",tmp/"peer.key","foreign",*addresses],
                        input=json.dumps(foreign),capture_output=True,text=True,check=True)
    assert json.loads(peer.stdout)["author"] != author
    def only_foreign():
        with sqlite3.connect(cache.as_uri()+"?mode=ro",uri=True) as conn:
            cards=[row["card"] for (body,) in conn.execute("SELECT body FROM pages")
                   for row in json.loads(body)["rows"]]
        assert not any(c["artist"]=="Artist" for c in cards),cards
        return cards==[foreign] and api()["cards"]==1
    wait(only_foreign,45)
    print("Both roles active, 2 originals and only 1 foreign card on disk",flush=True)
    with sqlite3.connect(db) as conn:
        conn.execute("UPDATE files SET available=0 WHERE id='0'")
    wait(lambda: report()["indexed"]==1 and not report()["withdrawing"],timeout=45)
    api(dict(mode="off",receive=False,revision=2),path=path)
    wait(lambda: report()["originals"]==report()["withdrawing"]==0)
    print("Selected, all, read, trust, exclude, withdraw and privacy OK")
    pid = int(workers.read_text().splitlines()[-1])
    app.kill()
    app.wait(timeout=8)

    def stopped():
        try:
            os.kill(pid, 0)
        except ProcessLookupError:
            return True
        return False

    wait(stopped, 6)
    # Simulate the previous quota constraint on an existing active node.
    with sqlite3.connect(db) as conn:
        old=conn.execute("SELECT * FROM mesh_volunteer").fetchone()
        ddl=conn.execute("SELECT sql FROM sqlite_master WHERE name='mesh_volunteer'").fetchone()[0]
        conn.execute("DROP TABLE mesh_volunteer")
        conn.execute(ddl.replace("1048576","2048"))
        conn.execute("INSERT INTO mesh_volunteer VALUES(?,?,?,?)",old)
    app, api = start()
    with sqlite3.connect(db) as conn:
        assert conn.execute("SELECT * FROM mesh_volunteer").fetchone()==old
        assert '1048576' in conn.execute("SELECT sql FROM sqlite_master WHERE name='mesh_volunteer'").fetchone()[0]
    wait(lambda: api()["seeds"] == 2)
    status = api()
    assert status["enabled"] and status["quota_mib"] == 8 and status["parts"] == 4
    sentinel = cache.parent / "unrelated"
    sentinel.touch()
    off = api(dict(enabled=False, quota_mib=8, revision=status["revision"]))
    assert not off["enabled"] and not off["running"] and not cache.exists() and sentinel.exists()
    api(dict(change, revision=status["revision"]), 409)
    count = workers.read_text()
    app.terminate()
    app.wait(timeout=8)
    _, api = start()
    assert not api()["enabled"] and not cache.exists() and workers.read_text() == count
    print("Opt-in, auth, pipe shutdown, restart, opt-out and cleanup OK")


if __name__ == "__main__":
    processes = []
    with tempfile.TemporaryDirectory() as temp:
        try:
            run(Path(temp), processes)
        finally:
            for proc in reversed(processes):
                if proc.poll() is None:
                    proc.terminate()
                    proc.wait(timeout=8)
