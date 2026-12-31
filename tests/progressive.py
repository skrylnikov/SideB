"""Verify cold playback with a deliberately slow encoder and a private synthetic library."""
import http.client
from concurrent.futures import ThreadPoolExecutor
import json
import os
from pathlib import Path
import secrets
import shutil
import subprocess
import sys
import tempfile
import time
from urllib.parse import urlsplit

root = Path(__file__).resolve().parents[1]
with tempfile.TemporaryDirectory(prefix="sideb-progressive-") as tmp:
    work = Path(tmp)
    music, cache = work / "music", work / "data/cache"
    music.mkdir()
    subprocess.run(["ffmpeg", "-v", "error", "-f", "lavfi", "-i",
                    "sine=frequency=910:sample_rate=48000:duration=90.013", "-metadata", "title=SideB fixture", str(music/"test.flac")], check=True)
    wrapper = work / "ffmpeg"
    wrapper.write_text(f"""#!/usr/bin/env python3
import os,sys,time
args=sys.argv[1:]
if "libopus" in args:
    with open("{work}/jobs","a") as out: print("start",file=out)
    if "96k" in args:
        open("{work}/busy","w").close()
        for _ in range(120):
            if os.path.exists("{work}/release"): break
            time.sleep(.1)
    if "48k" in args: sys.exit(1)
    if "pipe:1" in args and "160k" in args: args[args.index("-i"):args.index("-i")] = ["-readrate","12"]
os.execv({shutil.which("ffmpeg")!r},["ffmpeg",*args])
""")
    wrapper.chmod(0o700)
    env = dict(os.environ, SIDEB_PASSWORD=secrets.token_urlsafe(), SIDEB_MUSIC=str(music),
               SIDEB_DATA=str(cache.parent), SIDEB_DOWNLOADS=str(work / "downloads"),
               SIDEB_BIND="127.0.0.1:0", RUTRACKER_COOKIE="", PATH=tmp+":"+os.environ["PATH"])
    with subprocess.Popen(["target/debug/sideb"], cwd=root, env=env,
                          stdout=subprocess.PIPE, text=True) as server:
        try:
            api = urlsplit(server.stdout.readline().split()[1])
            def request(path, headers=None, method="GET", body=None):
                c = http.client.HTTPConnection("127.0.0.1", api.port, timeout=15)
                c.request(method, "/api/"+path, body=body, headers=headers or {})
                return c.getresponse()
            login = request("login", {"x-sideb":"1","Content-Type":"application/json"},
                            "POST",json.dumps(env["SIDEB_PASSWORD"]))
            cookie = login.getheader("Set-Cookie").split(";")[0]
            auth = {"Cookie":cookie}
            for _ in range(100):
                tracks = json.load(request("tracks",auth))["tracks"]
                if tracks: break
                time.sleep(0.05)
            path = "tracks/"+tracks[0]["id"]+"/opus160.m4a"
            def part(r):
                return request(path,dict(auth,Range="bytes="+r))
            assert part("99999999-").status == 416
            total = int(request(path,auth,"HEAD").getheader("Content-Length"))
            assert not (work/"jobs").exists()
            start = time.monotonic()
            probe = part("0-1")
            assert probe.status == 206 and len(probe.read()) == 2
            print("Probe", round(time.monotonic()-start,3), flush=True)
            if "--av" in sys.argv:
                subprocess.run(["ios/.build/early",api.geturl()+"/api/"+path],
                               env=dict(os.environ,TEST_COOKIE=cookie),check=True)
            early = part("0-32767").read()
            assert len(early)==32768 and not list(cache.glob("*160.m4a"))
            assert part("1024-8191").read()==early[1024:8192]
            print("First 32 KiB",round(time.monotonic()-start,3), flush=True)
            with ThreadPoolExecutor(2) as pool:
                web = pool.submit(lambda: request(path[:-4], auth).read())
                tail = part("-512").read()
                assert web.result().startswith(b"OggS")
            saved, = cache.glob("*160.m4a")
            data = saved.read_bytes()
            assert len(data)==total and data[:len(early)]==early and data[-512:]==tail
            assert request(path,auth).read()==data
            assert (work/"jobs").read_text().splitlines()==["start"]
            print("Complete",round(time.monotonic()-start,3), flush=True)
            subprocess.run(["ffmpeg","-v","error","-xerror","-i",str(saved),"-f","null","-"],check=True)
            def packets(file):
                return subprocess.check_output(["ffmpeg","-v","error","-i",str(file),"-map","0:a:0",
                                                "-c:a","copy","-f","data","pipe:1"])
            ogg, = cache.glob("*160.opus")
            assert packets(saved) == packets(ogg)
            tags = subprocess.check_output(["ffprobe","-v","error","-show_entries",
                                            "stream_tags=title",str(ogg)])
            assert b"SideB fixture" in tags
            web64 = path.replace("160.m4a","64")
            assert request(web64,auth).read().startswith(b"OggS")
            mp4 = request(web64+".m4a",auth).read()
            assert mp4[4:8]==b"ftyp"
            assert packets(next(cache.glob("*64.opus"))) == packets(next(cache.glob("*64.m4a")))
            assert (work/"jobs").read_text().splitlines()==["start","start"]
            print("Both directions, concurrent readers, tags, one encode per rate OK")
            # Hold one bulk job open. A second download must queue until an
            # AVPlayer range request promotes it without starting a duplicate.
            bulk = dict(auth, **{"X-SideB-Download":"1"})
            def download(rate):
                return request(path.replace("160",str(rate)),bulk).read()
            with ThreadPoolExecutor(2) as pool:
                slow = pool.submit(download,96)
                for _ in range(100):
                    if (work/"busy").exists(): break
                    time.sleep(.05)
                assert (work/"busy").exists()
                waiting = request(path.replace("160","80"),bulk)
                try:
                    time.sleep(.25)
                    assert len((work/"jobs").read_text().splitlines())==3
                    probe = request(path.replace("160","80"),dict(auth,Range="bytes=0-1"))
                    assert probe.status==206 and len(probe.read())==2
                    assert not slow.done()
                    assert len(waiting.read())>1000
                finally:
                    (work/"release").touch()
                assert len(slow.result())>1000
                assert len((work/"jobs").read_text().splitlines())==4
                print("Playback promoted ahead of blocked download OK")
            try:
                request(path.replace("160","48"),auth).read()
                raise AssertionError("failed encode looked complete")
            except (http.client.IncompleteRead,http.client.RemoteDisconnected): pass
            assert not list(cache.glob("*48.m4a"))
        finally:
            server.terminate()
