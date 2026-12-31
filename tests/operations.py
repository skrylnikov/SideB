"""Run after building SideB and web/dist. Uses an isolated library."""
import json
import os
import secrets
import sqlite3
import subprocess
import tempfile
import time
import urllib.request
from http.cookiejar import CookieJar
from pathlib import Path

root = Path(__file__).resolve().parents[1]
with tempfile.TemporaryDirectory(prefix="sideb-ops-") as tmp:
    music = Path(tmp) / "music"
    def ffmpeg(*args):
        subprocess.run(["ffmpeg", "-v", "error", *args], check=True)

    for name in ("blue", "mono", "broken", "empty", "remote"):
        folder = music / name
        folder.mkdir(parents=True)
        ffmpeg("-f", "lavfi", "-i", "anullsrc", "-t", "1", "-metadata",
               "title=" + name, folder / "test.mp3")
    ffmpeg("-f", "lavfi", "-i", "color=0x0099cc:s=64x64", "-frames:v", "1", music / "blue/cover.jpg")
    ffmpeg("-f", "lavfi", "-i", "color=gray:s=64x64", "-frames:v", "1", music / "mono/cover.png")
    ffmpeg("-i", music / "blue/test.mp3", "-i", music / "blue/cover.jpg",
           "-map", "0:a", "-map", "1:v", "-c", "copy", "-disposition:v", "attached_pic",
           "-metadata", "title=embedded", music / "embedded.mp3")
    (music / "broken/cover.jpg").write_bytes(b"bad")
    (music / "unreadable.mp3").write_bytes(b"bad")
    env = dict(os.environ, SIDEB_PASSWORD=secrets.token_urlsafe(),
               SIDEB_MUSIC=str(music), SIDEB_DATA=tmp + "/data",
               SIDEB_DOWNLOADS=tmp + "/downloads", SIDEB_BIND="127.0.0.1:0",
               SIDEB_SIFTMESH_BIN=tmp + "/disabled")
    with subprocess.Popen(["target/debug/sideb"], cwd=root, env=env,
                          stdout=subprocess.PIPE, text=True) as server:
        try:
            url = server.stdout.readline().strip().split()[1]
            client = urllib.request.build_opener(urllib.request.HTTPCookieProcessor(CookieJar()))
            def api(path, body=None):
                req = urllib.request.Request(url + "/api/" + path,
                    None if body is None else json.dumps(body).encode(),
                    {"Content-Type": "application/json", "x-sideb": "1"})
                with client.open(req, timeout=5) as response:
                    return json.loads(response.read() or "null")

            api("login", env["SIDEB_PASSWORD"])
            def wait_for(predicate):
                for _ in range(120):
                    status = api("operations")
                    if predicate(status):
                        return status
                    time.sleep(.25)
                raise AssertionError(status)

            wait_for(lambda s: s["scan"] != "running")
            with sqlite3.connect(tmp + "/data/sideb.db") as db:
                db.execute("UPDATE files SET tags=json_set(tags,'$.release','test') WHERE json_extract(tags,'$.title')='remote'")
                db.execute("INSERT INTO release_art VALUES('test',?,0)", ((music / "blue/cover.jpg").read_bytes(),))
            report = wait_for(lambda s: s["counts"].get("color") == 3 and not s["counts"].get("pending"))
            print(report, flush=True)
            assert report["counts"]["neutral"] == report["counts"]["missing"] == report["counts"]["error"] == 1
            assert any("unreadable.mp3" in row[1] for row in report["issues"])
            tracks = api("tracks")["tracks"]
            assert {t["title"] for t in tracks if t["coverHue"] == 195} == {"blue", "embedded", "remote"}
            (music / "broken/cover.jpg").write_bytes((music / "blue/cover.jpg").read_bytes())
            (music / "unreadable.mp3").unlink()
            api("scan", {})
            api("operations/colors", {})
            wait_for(lambda s: s["counts"].get("color") == 4 and not s["issues"])
            print("Recalculation and recovery OK")
        finally:
            server.terminate()
