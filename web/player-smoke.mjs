import { chromium } from "playwright";
import assert from "node:assert/strict";
// Run against Vite. Intercept every API call, including listener writes.
const browser = await chromium.launch({ args: ["--mute-audio"] });
try {
  const page = await browser.newPage();
  const errors = [];
  page.on("pageerror", (e) => {
    errors.push(e.message);
    console.error(e);
  });
  page.setDefaultTimeout(5000);
  const tracks = ["A", "B", "C", "D"].map((id, i) => ({
    id,
    title: id,
    artist: "Example",
    album: i < 2 ? "First" : "Second",
    albumArtist: "Example",
    format: "wav",
    duration: 20,
    track: String(i + 1),
    disc: "1",
    recording: "",
    release: "",
    source: "file",
    revision: 0,
    cover: false,
  }));
  const wav = Buffer.alloc(44 + 8000 * 20, 128);
  Buffer.from(
    "524946460000000057415645666d74201000000001000100401f0000401f0000010008006461746100000000",
    "hex",
  ).copy(wav);
  wav.writeUInt32LE(wav.length - 8, 4);
  wav.writeUInt32LE(wav.length - 44, 40);
  const requests = [];
  await page.route("**/api/**", (route) => {
    const path = new URL(route.request().url()).pathname;
    if (path.endsWith("/audio")) {
      requests.push(path);
      const start = Number(
        route
          .request()
          .headers()
          .range?.match(/bytes=(\d+)/)?.[1] || 0,
      );
      return route.fulfill({
        status: 206,
        headers: {
          "accept-ranges": "bytes",
          "content-range": `bytes ${start}-${wav.length - 1}/${wav.length}`,
        },
        contentType: "audio/wav",
        body: wav.subarray(start),
      });
    }
    return route.fulfill({
      json: path === "/api/tracks" ? { version: 1, tracks, scan: "done" } : {},
    });
  });
  await page.addInitScript(() => {
    window.handlers = {};
    navigator.mediaSession.setActionHandler = (name, fn) =>
      (window.handlers[name] = fn);
    const play = HTMLMediaElement.prototype.play;
    HTMLMediaElement.prototype.play = function () {
      window.audio = this;
      return play.call(this);
    };
  });
  await page.goto(process.env.SIDEB_TEST_URL || "http://127.0.0.1:39872");
  const state = () => page.evaluate(() => JSON.parse(localStorage.sideb));
  const button = (name) => page.getByRole("button", { name, exact: true });
  const first = page.locator(".row .flex").first();
  const prepared = page.waitForResponse((r) => r.url().endsWith("/A/audio"));
  await first.hover();
  await prepared;
  assert.equal(await page.evaluate(() => !!window.audio), false);
  await first.click();
  await page.waitForFunction(() => window.audio.readyState >= 2);
  assert.equal(requests.filter((path) => path.endsWith("/A/audio")).length, 1);
  assert.equal(
    await page.evaluate(() => navigator.mediaSession.metadata.title),
    "A",
  );
  await page.evaluate(() => window.handlers.seekto({ seekTime: 13 }));
  await page.waitForFunction(() => window.audio.currentTime > 13);
  await page
    .waitForRequest((r) => r.url().endsWith("/B/audio"), { timeout: 1500 })
    .catch(() => assert.ok(requests.includes("/api/tracks/B/audio")));
  await button("Добавить в очередь").nth(2).click();
  await page.getByText("Играть следующим", { exact: true }).click();
  assert.deepEqual((await state()).queue, ["A", "C", "B", "C", "D"]);
  await page.locator('footer [aria-label="Очередь"]').click();
  await page
    .locator(".queue-actions span")
    .first()
    .dragTo(page.locator(".row.editable").nth(1));
  assert.deepEqual((await state()).queue, ["A", "B", "C", "C", "D"]);
  await button("Поднять").nth(1).click();
  await button("Опустить").first().click();
  await button("Удалить из очереди").nth(1).click();
  assert.deepEqual((await state()).queue, ["A", "B", "C", "D"]);
  await page.reload();
  await page.locator(".row .flex").first().waitFor();
  assert.equal((await state()).index, 0);
  assert.ok((await state()).at >= 13);
  await page.setViewportSize({ width: 375, height: 780 });
  await page.locator('footer [aria-label="Очередь"]').click();
  assert.ok(
    await page.evaluate(
      () => document.documentElement.scrollWidth <= innerWidth,
    ),
  );
  await button("Таймер сна").click();
  await page.getByText("До конца трека", { exact: true }).click();
  await page.evaluate(() => window.handlers.play());
  await page.waitForFunction(() => !window.audio.paused);
  await page.evaluate(() => (window.audio.currentTime = 19.9));
  await page.waitForFunction(
    () => navigator.mediaSession.metadata.title === "B",
  );
  assert.equal(await page.evaluate(() => window.audio.paused), true);
  assert.ok(requests.includes("/api/tracks/B/audio"));
  await page.evaluate(async () => {
    const p = (window.player = await import(
      performance
        .getEntriesByType("resource")
        .find((r) => new URL(r.name).pathname === "/src/player.ts").name
    ));
    const [a, b, c] = p.library.get();
    p.tune("Для меня", false, a);
    p.enqueue(c, true);
    p.enqueue(b, false);
    p.like(a);
  });
  assert.deepEqual((await state()).queue.slice(-2), ["C", "B"]);
  await page.evaluate(() => window.handlers.nexttrack());
  assert.equal((await state()).decision, undefined);
  assert.equal((await state()).pinned, 1);
  await page.evaluate(() => window.handlers.nexttrack());
  assert.equal((await state()).pinned, 0);
  assert.equal((await state()).wave, "Для меня");
  await page.evaluate(async () => {
    const p = window.player;
    p.start(p.library.get());
    p.setSleep("album");
  });
  for (const title of ["B", "C"]) {
    await page.waitForFunction(
      () => window.audio.readyState >= 2 && !window.audio.paused,
    );
    await page.evaluate(() => (window.audio.currentTime = 19.9));
    await page.waitForFunction(
      (t) => navigator.mediaSession.metadata.title === t,
      title,
    );
  }
  assert.equal(await page.evaluate(() => window.audio.paused), true);
  await page.evaluate(async () => {
    const p = window.player;
    p.toggle();
    p.setSleep(Date.now() + 100);
  });
  await page.waitForFunction(() => window.audio.paused);
  // A single played result opens an artist query, followed by a narrower album query.
  const lookups = [];
  const offer = (n, album = "First") => {
    const card = {
      artist: "Example",
      album,
      title: n === 1 ? "A" : "Mesh " + n,
      year: 2023,
    };
    return {
      card,
      playable: {
        ...card,
        id: "mesh-" + String(n).padStart(32, "0"),
        track: String(n),
        disc: "1",
        meshVersion: "a".repeat(64) + "-0",
        cover: true,
        origin: "SiftMesh",
        duration: 20,
      },
    };
  };
  await page.route("**/api/siftmesh/community", (r) =>
    r.fulfill({ json: { receive: true } }),
  );
  await page.route("**/api/catalog/artist", (r) =>
    r.fulfill({ json: { tracks: [] } }),
  );
  let streamed = 0;
  await page.route("**/api/siftmesh/community/search", (r) => {
    const { text } = r.request().postDataJSON();
    lookups.push(text);
    const hits = [
      offer(1),
      offer(3),
      offer(4),
      offer(5),
      offer(6),
      { ...offer(7), stale: true },
    ];
    if (text === "Remote") {
      for (const hit of hits) hit.card.artist = hit.playable.artist = "Remote";
    } else if (text === "Example First") hits.push(offer(8));
    else hits.push(offer(9, "Third"));
    if (r.request().headers().accept === "application/x-ndjson") {
      streamed++;
      return r.fulfill({
        contentType: "application/x-ndjson",
        body:
          JSON.stringify({
            preview: "cache",
            hits: [{ card: offer(2).card }],
          }) +
          "\n" +
          JSON.stringify({ hits, partial: true }) +
          "\n",
      });
    }
    return r.fulfill({ json: { hits, partial: true } });
  });
  await page.route("**/api/siftmesh/audio/**", (r) =>
    r.fulfill({ contentType: "audio/wav", body: wav }),
  );
  await page.route("**/api/tracks/mesh-*/cover?size=*", (r) =>
    new URL(r.request().url()).pathname.endsWith("9/cover")
      ? r.fulfill({ status: 404 })
      : r.fulfill({
          contentType: "image/svg+xml",
          body: '<svg xmlns="http://www.w3.org/2000/svg" width="32" height="32"><rect width="32" height="32" fill="blue"/></svg>',
        }),
  );
  await page.evaluate((t) => window.player.playCommunity(t), offer(3).playable);
  await page.waitForFunction(
    () => document.querySelector("footer img.cover")?.naturalWidth === 32,
  );
  assert.match(
    await page.locator("footer img.cover").getAttribute("src"),
    /size=128$/,
  );
  await page.locator("footer .open-player").click();
  await page.locator('.now-art img[src$="size=1000"]').waitFor();
  await button("Открыть очередь").click();
  await page.locator(".upcoming-song").first().waitFor();
  await page.keyboard.press("Escape");
  await page.locator(".upcoming-song").first().waitFor({ state: "hidden" });
  await page.locator(".now-playing").waitFor();
  await page.keyboard.press("Escape");
  await page.locator("footer .now-credit").first().click();
  const dialog = page.getByRole("dialog");
  await dialog
    .locator(".artist-columns")
    .getByText("Third", { exact: true })
    .waitFor();
  await dialog
    .locator(".release-grid button", { hasText: "Third" })
    .locator(".cover.sleeve")
    .waitFor();
  await dialog.locator('.release-grid img[src$="size=640"]').first().waitFor();
  await dialog
    .locator(".artist-columns")
    .getByText("First", { exact: true })
    .click();
  await dialog.getByText("Mesh 8", { exact: true }).waitFor();
  assert.deepEqual(lookups, ["Example", "Example First"]);
  assert.deepEqual(await dialog.locator(".album-song b").allTextContents(), [
    "A",
    "B",
    "Mesh 3",
    "Mesh 4",
    "Mesh 5",
    "Mesh 6",
    "Mesh 8",
  ]);
  assert.deepEqual((await state()).queue, [offer(3).playable.id]);
  await dialog.getByText("Mesh 8", { exact: true }).click();
  assert.equal((await state()).queue.at(-1), offer(8).playable.id);
  assert.equal(
    await page.evaluate(
      () => window.player.playable.get().filter((t) => t.meshVersion).length,
    ),
    5,
  );
  await page.keyboard.press("Escape");
  await dialog.waitFor({ state: "hidden" });
  await button("Поиск").click();
  const sources = [];
  await page.route("**/api/playlists", (r) =>
    r.fulfill({
      json: [{ id: 1, name: "Example mix", content: { items: [] } }],
    }),
  );
  page.on("request", (r) => {
    const path = new URL(r.url()).pathname;
    if (path.startsWith("/api/search/") || path === "/api/catalog/artist")
      sources.push(path);
  });
  const search = page.getByLabel("Поиск по библиотеке");
  await search.fill("Example");
  assert.deepEqual(sources, []);
  assert.equal(lookups.length, 2);
  await search.press("Enter");
  const results = page.locator(".global-search");
  await results.getByText("Треки в медиатеке · 4").waitFor();
  await results.getByText("Плейлист · Example mix").waitFor();
  const top = results.locator("h1 + button.search-artist");
  await top.getByText("Example", { exact: true }).waitFor();
  assert.equal(await results.getByText("Исполнитель · Example").count(), 0);
  await results.getByText("Все 7").click();
  await results.getByText("Mesh 9", { exact: false }).first().waitFor();
  assert.ok(
    await page.evaluate(
      () => document.documentElement.scrollWidth <= innerWidth,
    ),
  );
  assert.deepEqual(sources, []);
  assert.equal(lookups.length, 3);
  assert.equal(streamed, 1);
  await search.fill("First");
  assert.equal(await results.count(), 0);
  await search.press("Enter");
  await results.getByText("Все 7").click();
  assert.equal(await top.count(), 0);
  await search.fill("Remote");
  await search.press("Enter");
  await top.getByText("Remote", { exact: true }).waitFor();
  assert.deepEqual(sources, []);
  await top.click();
  await dialog.getByText("Remote", { exact: true }).first().waitFor();
  await dialog
    .locator(".artist-columns")
    .getByText("First", { exact: true })
    .waitFor();
  assert.deepEqual(sources, []);
  assert.deepEqual(errors, []);
  await page.evaluate(async () => {
    const { refresh, scan } = await import("/src/api.ts");
    const original = window.fetch;
    const tracks = window.player.library.get();
    const updated = tracks.map((track) => ({ ...track, title: "Updated" }));
    let release;
    const slow = new Promise((resolve) => {
      release = () =>
        resolve(Response.json({ version: 2, tracks, scan: "running" }));
    });
    let requests = 0;
    window.fetch = (url, init) => {
      if (String(url).startsWith("/api/tracks?"))
        return ++requests === 1
          ? slow
          : Promise.resolve(
              Response.json({ version: 3, tracks: updated, scan: "done" }),
            );
      return original(url, init);
    };
    try {
      const first = refresh();
      await refresh();
      release();
      await first;
      if (
        scan.get() !== "done" ||
        window.player.library.get()[0].title !== "Updated"
      )
        throw Error("A stale catalog response replaced the latest scan");
    } finally {
      window.fetch = original;
    }
  });
  console.log("Player smoke passed");
} finally {
  await browser.close();
}
