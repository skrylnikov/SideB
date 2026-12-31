import { silentAudio, assertSilent } from "./silent-audio.mjs";
import assert from "node:assert/strict";
import { execFileSync } from "node:child_process";
import { mkdtempSync, readFileSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { firefox } from "playwright";
import { preview } from "vite";

// Keep each HTTP response open until Firefox has rendered the first half second.
const dir = mkdtempSync(join(tmpdir(), "sideb-stream-"));
const browser = await firefox.launch();
let server;
try {
  const tracks = ["flac", "opus", "mp3"].map((format) => ({
    id: format,
    title: format,
    artist: "Test",
    album: "Lab",
    format,
    duration: 12,
    track: "1",
    disc: "1",
    recording: "",
    release: "",
    source: "file",
    revision: 0,
    cover: false,
  }));
  const files = tracks.map(({ format }) => {
    const path = join(dir, "test." + format);
    execFileSync("ffmpeg", [
      "-v",
      "error",
      "-f",
      "lavfi",
      "-i",
      "anoisesrc=seed=71:d=12:r=44100:a=0.01",
      "-ac",
      "2",
      path,
    ]);
    return readFileSync(path);
  });
  const requests = [];
  let finish;
  server = await preview({
    configFile: false,
    preview: { host: "127.0.0.1", port: 0 },
    plugins: [
      {
        name: "test-stream",
        configurePreviewServer(s) {
          s.middlewares.use("/api", (req, res) => {
            const path = req.url.split("?")[0];
            const i = tracks.findIndex(
              (t) => path === "/tracks/" + t.id + "/audio",
            );
            if (i < 0) {
              res.setHeader("Content-Type", "application/json");
              return res.end(
                JSON.stringify(
                  path === "/tracks"
                    ? { tracks, version: 1, scan: "done" }
                    : {},
                ),
              );
            }
            requests.push(req.headers.range);
            const file = files[i],
              cut = Math.floor(file.length / 2);
            res.writeHead(206, {
              "Content-Type": "audio/" + tracks[i].format,
              "Content-Length": file.length,
              "Content-Range":
                "bytes 0-" + (file.length - 1) + "/" + file.length,
            });
            res.write(file.subarray(0, cut));
            finish = () => res.end(file.subarray(cut));
          });
        },
      },
    ],
  });
  const page = await browser.newPage();
  await page.addInitScript(silentAudio);
  page.setDefaultTimeout(7500);
  await page.addInitScript(() => {
    localStorage.setItem("sideb.volume", "0");
    window.AudioWorkletNode = class extends AudioWorkletNode {
      constructor(...args) {
        super(...args);
        this.port.addEventListener("message", ({ data }) => {
          window.progress = data;
          if (data.ended) (window.ends ??= []).push(data.at);
          window.delay ??= Math.round(performance.now() - window.clicked);
        });
      }
    };
    document.addEventListener(
      "click",
      () => (window.clicked = performance.now()),
      true,
    );
  });
  const scripts = [];
  page.on("request", (r) => {
    if (r.url().includes("/assets/") && r.url().endsWith(".js"))
      scripts.push(r.url());
  });
  const prepared = page.waitForResponse(
    (r) => r.url().includes("/assets/decode.worker-") && r.ok(),
  );
  await page.goto(server.resolvedUrls.local[0]);
  await assertSilent(page);
  await page.locator(".row .flex").first().waitFor();
  await prepared;
  assert.equal(requests.length, 0);
  const loaded = scripts.slice();
  await page.locator("footer .controls .play").click();
  for (let i = 0; i < tracks.length; i++) {
    await page.waitForFunction(
      () => window.progress?.at >= 0.5 && !window.progress.ended,
    );
    assert.equal(requests.length, i + 1);
    assert.equal(requests[i], "bytes=0-");
    console.log(
      "Playing before EOF",
      await page.evaluate(() => navigator.mediaSession.metadata.title),
    );
    if (!i)
      console.log(
        "Shuffle click to first render (ms)",
        await page.evaluate(() => window.delay),
      );
    finish();
    // 12 seconds forces the ten-second ring to wrap.
    await page.waitForFunction(
      (count) => window.ends?.length === count,
      i + 1,
      { timeout: 16000 },
    );
  }
  assert.deepEqual(await page.evaluate(() => window.ends), [12, 12, 12]);
  assert.deepEqual(scripts, loaded);
} finally {
  await browser.close();
  await server?.close();
  rmSync(dir, { recursive: true, force: true });
}
