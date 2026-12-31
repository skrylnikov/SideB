"""Check the signed bundle without a development PATH or existing library."""
import json
import sqlite3
import subprocess
import sys
import tempfile
import time
from pathlib import Path
from urllib.error import HTTPError
from urllib.request import Request, urlopen

app = Path(sys.argv[1]).resolve() if len(sys.argv) > 1 else Path(__file__).resolve().parents[1] / "desktop/target/SideB.app"
contents = app / "Contents"
bin_dir = contents / "MacOS"
resources = contents / "Resources"
assert not (resources / "web").exists()
with tempfile.TemporaryDirectory(prefix="sideb-bundle-") as tmp:
    root = Path(tmp).resolve()
    work, music = root / "work", root / "music"
    work.mkdir()
    music.mkdir()
    env = dict(PATH=f"{bin_dir}:/usr/bin:/bin", HOME=tmp, SIDEB_DATA=str(root / "data"),
               SIDEB_WORK=str(work), SIDEB_LIBRARIES=json.dumps([str(music)]),
               SIDEB_ALBUM_SOURCE="desktop", PYTHONDONTWRITEBYTECODE="1",
               SIDEB_INDEX_PYTHON=str(resources / "python/bin/python"))
    subprocess.run(["ffmpeg", "-v", "error", "-f", "lavfi", "-i", "anullsrc",
                    "-t", "45", str(music / "test.flac")], env=env, check=True)
    subprocess.run(["siftmesh-node", "community-volunteer", "--check"], env=env, check=True)
    subprocess.run(["fpcalc", "-version"], env=env, check=True)
    for attempt in range(2):
        with subprocess.Popen(["sideb-core", "--desktop"], cwd=resources, env=env, text=True,
                              stdin=subprocess.PIPE, stdout=subprocess.PIPE) as core:
            try:
                base, token = json.loads(core.stdout.readline())
                assert base.startswith("http://127.0.0.1:") and token
                try:
                    urlopen(Request(base + "/", headers={"Cookie": "sideb=" + token}), timeout=4)
                    raise AssertionError("Unexpected desktop web client")
                except HTTPError as e:
                    assert e.code == 404
                try:
                    urlopen(base + "/api/desktop/tracks", timeout=4)
                    raise AssertionError("Missing session guard")
                except HTTPError as e:
                    assert e.code == 401

                def api(path, body=None):
                    data = None if body is None else json.dumps(body).encode()
                    return urlopen(Request(base + "/api/" + path, data, headers={
                        "Cookie": "sideb=" + token, "x-sideb": "1",
                        "Content-Type": "application/json"}), timeout=10)

                for _ in range(150):
                    if json.load(api("desktop/scan")) != "running":
                        break
                    time.sleep(0.2)
                track, = json.load(api("desktop/tracks"))["tracks"]
                assert track["localFile"] == str(music / "test.flac")
                assert "localFile" not in json.load(api("tracks"))["tracks"][0]
                assert json.load(api("siftmesh/albums"))["enabled"]
                assert json.load(api("siftmesh/community"))["mode"] == "off"
                assert not json.load(api("jobs"))
                if not attempt:
                    track_id = track["id"]
                    query = dict(mode=0, limit=6, seed=10)
                    pick, = json.load(api("recommendations", query))
                    assert pick["id"] == track_id and pick["reason"] and "localFile" not in pick
                    assert len(pick["context"]) == 7 and pick["context"][-1] == 1
                    assert json.load(api("recommendations", dict(query, recent=[track_id]))) == []
                    key = track.get("recording") or track_id
                    skipped, = json.load(api("recommendations", dict(query, skipped=[key])))
                    assert skipped["score"] < pick["score"]
                    event = dict(track=key, context=pick["context"], situation="work")
                    api("listener", [dict(event, id="liked", kind="like", value=True)]).close()
                    profile = json.load(api("listener"))["profile"]
                    assert profile["contexts"]["work"]["count"] == 1
                    api("listener", [dict(event, id="quick", kind="skip", seconds=3)]).close()
                    assert json.load(api("listener"))["profile"] == profile
                    with sqlite3.connect(root / "data/sideb.db") as db:
                        assert db.execute("SELECT kind,seconds,reward FROM listening_events "
                                          "WHERE event_id='quick'").fetchone() == ("skip", 3, None)
                    assert api(f"tracks/{track_id}/opus160").read(4) == b"OggS"
                    subprocess.run([env["SIDEB_INDEX_PYTHON"], "research/build_lab.py",
                                    "--data", env["SIDEB_DATA"], "--auto"], env=env,
                                   cwd=resources, timeout=30, check=True)
                    assert track_id in json.loads((root / "data/lab.json").read_text())["ids"]
                else:
                    assert track["id"] == track_id and token != last
                last = token
            finally:
                core.stdin.close()
                if core.wait(timeout=5) != 0:
                    raise RuntimeError("Core did not stop cleanly")
    print("Bundled tools, private catalog, DSP, Opus, sessions and restart OK")
