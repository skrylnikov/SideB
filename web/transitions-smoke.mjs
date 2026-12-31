import { chromium, firefox, webkit } from "playwright";
import { execFileSync } from "node:child_process";
import { mkdtempSync, readFileSync, unlinkSync, rmdirSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import assert from "node:assert/strict";
// Test the rendered PCM, not just the gap between JS events.
const browser = await (
  process.argv.includes("--webkit")
    ? webkit
    : process.argv.includes("--firefox")
      ? firefox
      : chromium
).launch();
const base = process.env.SIDEB_TEST_URL || "http://127.0.0.1:39872";
try {
  const page = await browser.newPage({
    viewport: { width: 375, height: 780 },
    hasTouch: true,
  });
  page.setDefaultTimeout(7500);
  const errors = [];
  page.on("pageerror", (error) => {
    errors.push(error.message);
    console.error(error);
  });
  const tracks = ["A", "B", "C"].map((id, i) => ({
    id,
    title: id,
    artist: "Test",
    album: "Lab",
    albumArtist: "Test",
    track: String(i + 1),
    disc: "1",
    duration: 4,
    format: "flac",
    cover: false,
    source: "file",
    revision: 0,
    recording: "",
    release: "",
  }));
  const dir = mkdtempSync(join(tmpdir(), "sideb-cue-"));
  const pcm = tracks.map((t, i) => {
    const path = join(dir, t.id + ".flac");
    execFileSync("ffmpeg", [
      "-v",
      "error",
      "-f",
      "lavfi",
      "-i",
      "aevalsrc=" +
        (i === 0 ? 0.125 : 0.25) +
        (i ? ":s=48000:d=4" : ":s=44100:d=4"),
      path,
    ]);
    const data = readFileSync(path);
    unlinkSync(path);
    return data;
  });
  const file = join(dir, "test.mp3");
  execFileSync("ffmpeg", [
    "-v",
    "error",
    "-f",
    "lavfi",
    "-i",
    "sine=frequency=880:sample_rate=48000:duration=2",
    "-b:a",
    "192k",
    file,
  ]);
  const mp3 = readFileSync(file);
  execFileSync("ffmpeg", [
    "-v",
    "error",
    "-f",
    "lavfi",
    "-i",
    "sine=frequency=440:sample_rate=48000:duration=2",
    file + ".opus",
  ]);
  const opus = readFileSync(file + ".opus");
  unlinkSync(file + ".opus");
  unlinkSync(file);
  rmdirSync(dir);
  let codec = "flac";
  let failNext = false;
  const events = [];
  const requests = [];
  await page.route("**/api/**", (route) => {
    const req = route.request(),
      path = new URL(req.url()).pathname;
    if (path === "/api/listener" && req.method() === "POST")
      events.push(...req.postDataJSON());
    if (/\/(audio|gapless)$/.test(path)) requests.push(req.headers().range);
    if (path.endsWith("/audio")) {
      if (failNext) {
        failNext = false;
        return route.fulfill({ body: "bad stream" });
      }
      const i = tracks.findIndex((t) => path.includes("/" + t.id + "/"));
      const format = codec === "mixed" ? ["mp3", "opus", "flac"][i] : codec;
      const body = format === "mp3" ? mp3 : format === "opus" ? opus : pcm[i];
      return route.fulfill({
        body,
        headers: {
          "content-length": String(body.length),
          "content-type":
            format === "mp3"
              ? "audio/mpeg"
              : format === "opus"
                ? "audio/ogg"
                : "audio/flac",
        },
      });
    }
    return route.fulfill({
      json: path === "/api/tracks" ? { version: 1, tracks, scan: "done" } : {},
    });
  });
  await page.addInitScript(() => {
    localStorage.setItem(
      "sideb.quality.v3",
      JSON.stringify({ gapless: true, crossfade: 2 }),
    );
    window.samples = [];
    window.cues = [];
    window.AudioWorkletNode = class extends AudioWorkletNode {
      constructor(...args) {
        super(...args);
        this.port.addEventListener("message", ({ data }) => {
          if (data.ended) window.cues.push(data);
        });
      }
    };
    const play = HTMLMediaElement.prototype.play;
    HTMLMediaElement.prototype.play = function () {
      window.native = this;
      this.muted = true;
      return play.call(this);
    };
    window.AudioContext = class extends AudioContext {
      constructor() {
        super({ sampleRate: 48000 });
        // Measure the actual mix, but never send test tones to the speakers.
        const silent = this.createGain();
        silent.gain.value = 0;
        silent.connect(this.destination);
        Object.defineProperty(this, "destination", { value: silent });
        const meter = this.createScriptProcessor(1024, 1, 1);
        meter.onaudioprocess = (e) =>
          window.samples.push(...e.inputBuffer.getChannelData(0));
        meter.connect(this.destination);
        const make = this.createGain.bind(this);
        this.createGain = () => {
          const gain = make();
          gain.connect(meter);
          this.createGain = make;
          return gain;
        };
      }
    };
  });
  await page.goto(base);
  const click = (name) =>
    page.getByRole("button", { name, exact: true }).click();
  await page.locator(".row .flex").first().click();

  await page.waitForFunction(
    () => navigator.mediaSession.metadata?.title === "B",
  );
  await page.waitForFunction(() => window.samples.some((x) => x > 0.2));
  const result = await page.evaluate(() => {
    const a = window.samples,
      begin = a.findIndex((v) => v > 0.1),
      end = a.findIndex((v) => v > 0.2);
    return {
      cues: window.cues,
      frames: end - begin,
      silence: a.slice(begin, end).filter((x) => x < 0.1).length,
    };
  });
  console.log("Album", result);
  assert.equal(result.silence, 0);
  assert.equal(result.frames, 4 * 48000);
  assert.match(requests[0], /^bytes=0-/);
  assert.equal(result.cues[0].at, 4);
  assert.equal(result.cues[0].overlap, 0);
  assert.equal(
    events.filter((e) => e.kind === "finish" && e.track === "A").length,
    1,
  );
  await click("Развернуть плеер");
  const player = page.locator(".now-playing");
  await player.waitFor();
  const swipe = async (dx, dy) => {
    const area = await page.locator(".now-art").boundingBox();
    const x = area.x + area.width / 2,
      y = area.y + area.height / 2;
    await page.mouse.move(x, y);
    await page.mouse.down();
    await page.mouse.move(x + dx, y + dy, { steps: 5 });
    await page.mouse.up();
  };
  await swipe(-88, 0);
  await page.waitForFunction(
    () => navigator.mediaSession.metadata?.title === "C",
  );
  await swipe(88, 0);
  await page.waitForFunction(
    () => navigator.mediaSession.metadata?.title === "B",
  );
  await click("Пауза");
  await click("Играть");
  // The rotating square reaches its widest bounds halfway between quarter turns.
  await page.addStyleTag({
    content: ".now-record .press { animation: none; transform: rotate(45deg) }",
  });
  for (const [width, height] of [
    [375, 780],
    [320, 640],
    [780, 375],
  ]) {
    await page.setViewportSize({ width, height });
    assert.ok(await player.evaluate((el) => el.scrollWidth <= innerWidth));
    assert.ok(
      await player
        .locator(".controls")
        .evaluate((el) => el.getBoundingClientRect().bottom <= innerHeight),
    );
  }
  await page.setViewportSize({ width: 375, height: 780 });
  await swipe(0, 100);
  await player.waitFor({ state: "hidden" });
  await page.evaluate(async () => {
    const url = performance
      .getEntriesByType("resource")
      .find((r) => new URL(r.name).pathname === "/src/player.ts").name;
    const p = (window.p = await import(url));
    const [a, b] = p.library.get();
    window.samples = [];
    window.cues = [];
    p.tune("Для меня", false, a);
    p.enqueue(b, true);
  });
  await page.waitForFunction(() => window.p.position.get() > 2.4);
  await page.evaluate(() => window.p.toggle());
  const at = await page.evaluate(() => window.p.position.get());
  await page.waitForTimeout(350);
  assert.equal(await page.evaluate(() => window.p.position.get()), at);
  await page.evaluate(() => window.p.toggle());
  await page.waitForFunction(
    () => navigator.mediaSession.metadata?.title === "B",
  );
  const mix = await page.evaluate(() => {
    const a = window.samples;
    return {
      overlap: window.cues[0].overlap,
      at: window.p.position.get(),
      ramp: a.filter((v) => v > 0.13 && v < 0.24).length,
      anomaly: a.findIndex((x) => x > 0.251),
      frames: a.length,
      peak: a.reduce((x, y) => Math.max(x, y), 0),
    };
  });
  console.log("Wave", mix);
  assert.ok(Math.abs(mix.overlap - 2) < 0.001);
  assert.ok(mix.at >= 1.99 && mix.at < 2.5);
  assert.ok(mix.ramp > 70000 && mix.peak <= 0.251);
  await page.evaluate(() => {
    window.p.seek(1, false);
    window.p.setSleep("track");
    window.p.seek(3.7, false);
  });
  await page.waitForFunction(
    () => !window.p.playing.get() && window.p.sleep.get() === null,
  );
  codec = "mixed";
  requests.length = 0;
  await page.evaluate(() => {
    window.samples = [];
    window.cues = [];
    window.p.update(
      window.p.library.get().map((t, i) => ({
        ...t,
        format: ["mp3", "opus", "flac"][i],
        duration: i === 2 ? 4 : 2,
      })),
    );
    window.p.start(window.p.library.get());
  });
  await page.waitForFunction(() => window.cues.length >= 2);
  const frames = await page.evaluate(() =>
    window.cues.map((c) => Math.round(c.at * 48000)),
  );
  console.log("MP3 → Opus → FLAC", frames, requests);
  assert.deepEqual(frames, [96000, 96000]);
  assert.deepEqual(requests, ["bytes=0-", "bytes=0-", "bytes=0-"]);
  assert.ok(await page.evaluate(() => !window.native));
  requests.length = 0;
  await page.evaluate(() => window.p.shuffle());
  await page.waitForFunction(
    () => window.p.playing.get() && window.p.position.get() > 0.4,
  );
  assert.ok(requests.length && requests.every((range) => range));
  failNext = true;
  await page.evaluate(() => {
    window.p.start(window.p.library.get());
  });
  await page.waitForFunction(
    () =>
      window.native?.currentTime > 0.2 &&
      window.p.playing.get() &&
      navigator.mediaSession.metadata?.title === "A",
  );
  assert.deepEqual(errors, []);
  console.log("Transitions and full-screen controls passed");
} finally {
  await browser.close();
}
