"""Authenticated streaming search against two isolated direct SiftMesh holders."""
import http.cookiejar
import json
import os
from pathlib import Path
import secrets
import subprocess
import tempfile
import urllib.request

from volunteer import node, port, root


def run(tmp, processes):
    dead = subprocess.check_output([node, "keygen", tmp/"offline.key"], text=True).strip()
    offline = f"/ip4/127.0.0.1/tcp/{port()}/p2p/{dead}"
    addresses = []
    for i in range(2):
        listen = port()
        proc = subprocess.Popen(
            [node, "community-volunteer", "--supervised", tmp/str(i), "2", offline],
            env=dict(PATH=os.environ["PATH"], SIFTMESH_DIRECT_LISTEN=f"127.0.0.1:{listen}"),
            stdin=subprocess.PIPE, stdout=subprocess.PIPE, text=True)
        processes.append(proc)
        status = json.loads(proc.stdout.readline())
        assert status["listener"]
        addresses.append(f"/ip4/127.0.0.1/tcp/{listen}/p2p/{status['peer']}")
    card = dict(artist="Тест", title="Пример", album="Demo")
    receipt = subprocess.check_output([node, "community-publish", tmp/"author.key", "test", *addresses],
                                      input=json.dumps(card), text=True, timeout=16)
    assert json.loads(receipt)["copies"] == 2

    (tmp/"music").mkdir()
    env = dict(PATH=os.environ["PATH"], HOME=str(tmp), SIDEB_PASSWORD=secrets.token_urlsafe(),
               SIDEB_BIND="127.0.0.1:0", SIDEB_SIFTMESH_BIN=str(node), SIDEB_DATA=str(tmp/"data"),
               SIDEB_MUSIC=str(tmp/"music"), SIDEB_DOWNLOADS=str(tmp/"downloads"), SIDEB_AUTO_INDEX="0",
               SIDEB_SIFTMESH_PEERS=" ".join(addresses))
    app = subprocess.Popen([root/"target/debug/sideb"], cwd=root, env=env, stdout=subprocess.PIPE, text=True)
    processes.append(app)
    base = app.stdout.readline().strip().split()[1] + "/api/"
    client = urllib.request.build_opener(urllib.request.ProxyHandler({}),
        urllib.request.HTTPCookieProcessor(http.cookiejar.CookieJar()))

    def post(path, body, stream=False):
        headers = {"Content-Type": "application/json", "x-sideb": "1"}
        if stream:
            headers["Accept"] = "application/x-ndjson"
        req = urllib.request.Request(base + path, data=json.dumps(body).encode(), headers=headers)
        with client.open(req, timeout=17) as res:
            if stream:
                assert res.headers.get_content_type() == "application/x-ndjson"
                return [json.loads(line) for line in res]
            if res.status != 204:
                return json.load(res)

    post("login", env["SIDEB_PASSWORD"])
    path = "siftmesh/community"
    post(path, dict(revision=0, receive=True))
    query = dict(text="Тест")
    for kind in ("live", "cache"):
        first, final = post(path+"/search", query, True)
        assert first["preview"] == kind and first["hits"][0]["card"]["title"] == card["title"]
        assert not {"appearance", "playable"}.intersection(first["hits"][0])
        assert "preview" not in final and len(final["hits"]) == 1
    assert post(path+"/search", query)["hits"] == final["hits"]
    post(path, dict(revision=1, receive=False))
    post(path, dict(revision=2, receive=True))
    first, final = post(path+"/search", query, True)
    assert first["preview"] == "live", "opt-out must clear the search cache"
    post(path+"/trust", dict(author=final["hits"][0]["author"], policy="blocked"))
    blocked, = post(path+"/search", query, True)
    assert "preview" not in blocked and not blocked["hits"]
    print("Stream, cache refresh, JSON compatibility and blocked author OK")


if __name__ == "__main__":
    processes = []
    with tempfile.TemporaryDirectory() as temp:
        try:
            run(Path(temp), processes)
        finally:
            for process in reversed(processes):
                if process.poll() is None:
                    process.terminate()
                    process.wait(timeout=8)
