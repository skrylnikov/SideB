"""Exercise automatic indexing with isolated 40s tones. Pass --clap to test local weights."""
import json
import os
import secrets
import subprocess
import sys
import tempfile
import time
from pathlib import Path
from urllib.request import build_opener, HTTPCookieProcessor, Request

root = Path(__file__).resolve().parents[1]
with tempfile.TemporaryDirectory(prefix="sideb-index-") as tmp:
    music = Path(tmp)/"music"
    music.mkdir()
    def tone(i, hz):
        subprocess.run(["ffmpeg","-v","error","-y","-f","lavfi","-i",
                        f"sine=frequency={hz}:duration=40","-metadata",f"artist=Artist {i}","-metadata",f"album=Album {i}",str(music/f"{i}.flac")],check=True)
    for i in range(4):
        tone(i, 200+i*150)
    subprocess.run(["ffmpeg","-v","error","-f","lavfi","-i",
                    "sine=frequency=800:duration=40[a];sine=frequency=950:duration=40[b];[a][b]concat=n=2:v=0:a=1",
                    str(music/"image.flac")],check=True)
    (music/"image.cue").write_text("""FILE "image.flac" WAVE
  TRACK 01 AUDIO
    TITLE "First"
    INDEX 01 00:00:00
  TRACK 02 AUDIO
    TITLE "Second"
    INDEX 01 00:40:00
""")
    password = secrets.token_urlsafe()
    env=dict(os.environ,SIDEB_DATA=tmp+"/data", SIDEB_DOWNLOADS=tmp+"/downloads",
             SIDEB_MUSIC=str(music),SIDEB_BIND="127.0.0.1:0",SIDEB_PASSWORD=password,
             SIDEB_AUTO_INDEX="1",SIDEB_SIFTMESH_BIN="/disabled")
    if "--clap" in sys.argv:
        env["SIDEB_CLAP_DIR"]=str(root/"data/clap")
    with subprocess.Popen(["target/debug/sideb"],cwd=root,env=env,stdout=subprocess.PIPE,text=True) as server:
        try:
            base=server.stdout.readline().strip().split()[1]+"/api/"
            client=build_opener(HTTPCookieProcessor())
            def api(path,body=None):
                req=Request(base+path,None if body is None else json.dumps(body).encode(),
                            {"Content-Type":"application/json","x-sideb":"1"})
                with client.open(req,timeout=10) as r:
                    return json.loads(r.read() or "null")
            api("login",password)
            def ready(n,old=None):
                for _ in range(150):
                    info=api("tracks?version=-1")["index"]
                    if info.get("stage")=="error":
                        raise RuntimeError(info)
                    if info.get("stage")=="ready" and info["revision"]!=old and info["done"]==n:
                        lab=api("lab")
                        assert len(lab["ids"])==n
                        assert len(lab["rankings"]["DSP"][0])==n-1
                        if "--clap" in sys.argv:
                            assert len(lab["rankings"]["CLAP Music"][0])==n-1
                        print(n,info["clap"],"ready",flush=True)
                        return info["revision"]
                    time.sleep(1)
                raise TimeoutError(info)
            rev=ready(6)
            track=next(t for t in api("tracks")["tracks"] if t["title"]=="Second")
            assert track["duration"]==40
            url=base+"tracks/"+track["id"]+"/"
            for kind in ("opus160.m4a","opus64","original"):
                with client.open(url+kind,timeout=15) as response:
                    output=Path(tmp)/kind
                    output.write_bytes(response.read())
                pcm=subprocess.check_output(["ffmpeg","-v","error","-i",str(output),
                                             "-ac","1","-ar","8000","-f","u8","-"])
                assert abs(len(pcm)-320000)<200, (kind,len(pcm))
                crossings=sum(a<128<=b for a,b in zip(pcm,pcm[1:]))
                assert abs(crossings-40*950)<100, (kind,crossings)
            assert api("tracks/"+track["id"]+"/waveform")
            assert api("tracks/"+track["id"]+"/gain")
            if "--lab" in sys.argv:
                env["SIDEB_TEST_URL"]=base.removesuffix("/api/")
                subprocess.run(["node","web/lab-smoke.mjs"],cwd=root,env=env,check=True)
            cache=Path(tmp)/"data/features-v1-dsp"
            before={p:p.stat().st_mtime_ns for p in cache.glob("*.npy")}
            tone(0,320)
            api("scan",{})
            rev=ready(6,rev)
            assert all(p.stat().st_mtime_ns==stamp for p,stamp in before.items())
            assert len(list(cache.glob("*.npy")))==7
            (music/"1.flac").unlink()
            api("scan",{})
            ready(5,rev)
        finally:
            server.terminate()
