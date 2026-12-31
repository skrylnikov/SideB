"""Delay selected Opus profiles. Forward byte-range requests to the isolated test server."""
from http.client import HTTPConnection
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
import json
import subprocess
import threading
import time
from urllib.parse import urlsplit


def run(env, desktop=False):
    endpoint = urlsplit(env["SIDEB_TEST_URL"])
    assert endpoint.hostname == "127.0.0.1"
    paths = {160: [], 64: []}
    if desktop:
        paths[48] = []

    ogg = {k: subprocess.check_output(["ffmpeg", "-v", "error", "-f", "lavfi", "-i", "anoisesrc=amplitude=0.0001:sample_rate=48000:seed=9",
             "-t", "90", "-c:a", "libopus", "-b:a", f"{k}k", "-ac", "2", "-vbr", "on", "-f", "ogg", "-"])
           for k in paths}
    served = []
    covers = []
    external_searches = []
    if desktop:
        # Desktop receives the PNG preview when it does not advertise JPEG XL.
        image = subprocess.check_output(["ffmpeg", "-v", "error", "-f", "lavfi", "-i",
            "color=green:s=128x128", "-frames:v", "1", "-c:v", "png", "-f", "image2pipe", "-"])
    class SlowStream(BaseHTTPRequestHandler):
        def do_POST(self):
            if desktop and self.path == "/api/catalog/artist":
                external_searches.append(self.path)
                return self.send_error(404)
            if not desktop or self.path != "/api/siftmesh/community/search":
                return self.send_error(404)
            text = json.loads(self.rfile.read(int(self.headers["Content-Length"])))["text"]
            assert text in ("Test", "Test Silence")
            def hit(key, title, stale=False):
                return dict(stale=stale, playable=dict(id="mesh-" + key * 32,
                    meshVersion="b" * 64 + "-0", title=title, artist="Test", album="Silence", duration=0,
                    cover=True, artworkHash="1" * 64))
            hits = [hit("e", "Discovered"), hit("f", "Test flac"), hit("1", "Expired", True)]
            if text == "Test Silence":
                hits.append(hit("2", "Album only"))
            data = json.dumps(dict(hits=hits, partial=True)).encode()
            if self.headers.get("Accept") == "application/x-ndjson":
                data = b'{"preview":"live","hits":[{"card":{"title":"First result"}}]}\n' + data + b'\n'
            self.send_response(200)
            self.send_header("Content-Length", str(len(data)))
            self.end_headers()
            self.wfile.write(data)

        def do_GET(self):
            if desktop and self.path.startswith("/api/search/"):
                external_searches.append(self.path)
                return self.send_error(404)
            if desktop and self.path.startswith("/api/tracks/mesh-") and "/cover?size=" in self.path:
                assert "sideb=" in self.headers.get("Cookie", "")
                assert self.headers.get("Accept") == "image/jxl"
                covers.append(self.path)
                self.send_response(200)
                self.send_header("Content-Type", "image/png")
                self.send_header("Content-Length", str(len(image)))
                self.end_headers()
                self.wfile.write(image)
                return
            if self.path.startswith("/api/siftmesh/wave/"):
                self.server.seed = self.path.split("/")[-1]
                track = dict(id="mac-" + "a"*32, meshVersion="b"*64 + "-0",
                             format="Torrent v2", duration=0, title="Range", artist="Test", album="")
                data = json.dumps(dict(remote=[track])).encode()
                self.send_response(200)
                self.send_header("Content-Type", "application/json")
                self.send_header("Content-Length", str(len(data)))
                self.end_headers()
                self.wfile.write(data)
                return
            if self.path.startswith("/api/siftmesh/audio/"):
                profile = urlsplit(self.path).path.split("/")[-1]
                if profile.startswith("opus"):
                    rate = int(profile[4:])
                    if "variant=" not in self.path:
                        self.send_response(307)
                        self.send_header("Location", urlsplit(self.path).path + "?variant=" + "b"*64 + "-0")
                        self.end_headers()
                        return
                    assert "sideb=" in self.headers.get("Cookie", "")
                    a, b = map(int, self.headers["Range"][6:].split("-"))
                    data = ogg[rate]
                    b = min(b, len(data) - 1)
                    served.append((rate, a, b))
                    if self.server.target == min(paths) and rate > self.server.target:
                        time.sleep(14)
                        return
                    self.send_response(206)
                    self.send_header("Content-Type","audio/ogg")
                    self.send_header("Content-Range",f"bytes {a}-{b}/{len(data)}")
                    self.send_header("Content-Length",str(b-a+1))
                    self.end_headers()
                    self.wfile.write(data[a:b+1])
                    return
                if not "?" in self.path:
                    self.send_response(307)
                    self.send_header("Location", self.path + "?variant=" + "b"*64 + "-0")
                    self.end_headers()
                    return
                self.path = f"/api/tracks/{self.server.seed}/opus160.m4a"
            profile = self.path.split("/")[-1]
            target = self.server.target
            if profile not in paths[target]:
                paths[target].append(profile)
            if profile in ("opus160.m4a","opus64.m4a") and int(profile[4:-4]) > target:
                time.sleep(15)
                return
            upstream = HTTPConnection("127.0.0.1", endpoint.port, timeout=10)
            try:
                upstream.request("GET", self.path, headers={
                    k: v for k, v in self.headers.items() if k.lower() in ("range", "cookie")
                })
                reply = upstream.getresponse()
                self.send_response(reply.status)
                for key, value in reply.getheaders():
                    if key.lower() in ("content-length", "content-type", "content-range", "accept-ranges"):
                        self.send_header(key, value)
                self.end_headers()
                self.wfile.write(reply.read())
            except (BrokenPipeError, ConnectionResetError):
                pass
            finally:
                upstream.close()

    servers = []
    try:
        for target in paths:
            proxy = ThreadingHTTPServer(("127.0.0.1", 0), SlowStream)
            servers.append(proxy)
            proxy.target = target
            threading.Thread(target=proxy.serve_forever, daemon=True).start()
            env[f"SIDEB_TEST_{target}"] = f"http://127.0.0.1:{proxy.server_port}"
        if desktop:
            subprocess.run(["desktop/target/debug/sideb-desktop"], env=env,
                           check=True, timeout=120)
            assert [*dict.fromkeys(k for k, _, _ in served)] == [160, 64, 48], served
            assert not external_searches, external_searches
            assert sorted(covers) == ["/api/tracks/mesh-" + key * 32 + "/cover?size=640" for key in ("a", "c")], covers
            print("Desktop adaptive Opus 160 → 64 → 48 OK")
            return
        subprocess.run(["ios/.build/smoke", "--audio"], env=env, check=True)
        assert set(k for k,a,b in served) == set(paths)
        assert not any(a <= len(ogg[160])//2 <= b for k,a,b in served if k == 160)
        print("All Ogg profiles requested, unplayed midpoint never downloaded")
        for target, requests in paths.items():
            assert requests == [f"opus{k}.m4a" for k in paths if k >= target], paths
    finally:
        for proxy in servers:
            proxy.shutdown()
            proxy.server_close()
