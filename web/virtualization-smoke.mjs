import { chromium } from "playwright";
import assert from "node:assert/strict";

const browser = await chromium.launch({ args: ["--mute-audio"] });
try {
  const page = await browser.newPage();
  const errors = [];
  page.on("pageerror", (e) => {
    console.error(e);
    errors.push(e.message);
  });
  page.setDefaultTimeout(5000);
  const tracks = Array.from({ length: 10000 }, (_, i) => ({
    id: String(i),
    title: "Song " + i,
    album: "Album " + Math.floor(i / 100),
    artist: "Artist " + Math.floor(i / 100),
    format: "wav",
    duration: 20,
    track: String((i % 100) + 1),
    disc: "1",
    added: i + 1,
    cover: false,
  }));
  const wav = Buffer.alloc(44 + 8000 * 20, 128);
  Buffer.from(
    "524946460000000057415645666d74201000000001000100401f0000401f0000010008006461746100000000",
    "hex",
  ).copy(wav);
  wav.writeUInt32LE(wav.length - 8, 4);
  wav.writeUInt32LE(wav.length - 44, 40);
  await page.route("**/api/**", (route) => {
    const path = new URL(route.request().url()).pathname;
    if (path.endsWith("/audio"))
      return route.fulfill({ contentType: "audio/wav", body: wav });
    return route.fulfill({
      json:
        path === "/api/tracks"
          ? { version: 1, tracks, scan: "done" }
          : path === "/api/enrichment"
            ? { sources: [], paused: [] }
            : {},
    });
  });
  await page.goto(process.env.SIDEB_TEST_URL || "http://127.0.0.1:39872");
  const button = (name) => page.getByRole("button", { name, exact: true });
  const rows = page.locator(".row .flex");
  await rows.first().waitFor();
  assert.equal(await rows.count(), 8);
  assert.equal(await page.locator(".shelf button").count(), 5);
  await button("Поиск").click();
  await page.getByPlaceholder("Поиск по библиотеке").fill("Song 4321");
  await rows.getByText("Song 4321").waitFor();
  assert.equal(await rows.count(), 1);
  await page.locator(".row .favorite").click();
  await page.getByPlaceholder("Поиск по библиотеке").clear();
  await button("Любимые").click();
  await rows.getByText("Song 4321").waitFor();
  assert.equal(await rows.count(), 1);
  await page.locator(".row .favorite").click();
  await page.getByText("Нажмите на сердце рядом с треком").waitFor();
  await button("Треки").click();
  await page.getByLabel("Сортировка").selectOption("recent");
  await rows.first().getByText("Song 9999").waitFor();
  await page.getByLabel("Сортировка").selectOption("default");
  await rows.getByText("Song 0", { exact: true }).waitFor();
  const bottom = async () => {
    // Virtuoso initially mounts one row to measure the scroll range.
    await page.locator("main [data-index]").nth(1).waitFor();
    await page.evaluate(() => scrollTo(0, document.body.scrollHeight));
  };
  await bottom();
  await rows.getByText("Song 9999").waitFor();
  assert.ok((await rows.count()) < 60);
  await rows.getByText("Song 9999").click();
  await page.locator("footer").getByText("Song 9999").first().waitFor();
  await page.evaluate(() => scrollTo(0, 0));
  await button("Альбомы").click();
  await page.locator(".card").first().waitFor();
  const search = page.getByPlaceholder("Поиск по библиотеке");
  await search.fill("Song 4321");
  await page.locator(".card").getByText("Album 43", { exact: true }).waitFor();
  assert.equal(await page.locator(".card").count(), 1);
  await page.locator(".card-open").click();
  const modal = page.locator(".mantine-Modal-content");
  await modal.getByText("Song 4300", { exact: true }).waitFor();
  await page.keyboard.press("Escape");
  await modal.waitFor({ state: "hidden" });
  await search.clear();
  await bottom();
  await page.locator(".card").getByText("Album 99", { exact: true }).waitFor();
  assert.ok((await page.locator(".card").count()) < 80);
  await page.locator(".card-open").last().click();
  await modal.locator(".result").first().waitFor();
  await modal.evaluate((el) => el.scrollTo(0, el.scrollHeight));
  await modal.getByText("Song 9999", { exact: true }).waitFor();
  assert.equal(await modal.locator(".track-number").nth(-2).innerText(), "99");
  await modal.locator(".album-song.active").getByText("Song 9999").waitFor();
  assert.ok((await modal.locator(".result").count()) < 70);
  await page.keyboard.press("Escape");
  await modal.waitFor({ state: "hidden" });
  await page.setViewportSize({ width: 390, height: 844 });
  await page.evaluate(() => scrollTo(0, 0));
  await button("Меню").click();
  await button("Исполнители").click();
  await page.locator(".card").getByText("Artist 0", { exact: true }).waitFor();
  await button("Список").click();
  await page.locator(".as-list .card-open").first().waitFor();
  await page.getByLabel("Сортировка").selectOption("count");
  await bottom();
  await page.locator(".card").getByText("Artist 99", { exact: true }).waitFor();
  await button("Очередь").click();
  await rows.getByText("Song 0", { exact: true }).waitFor();
  await bottom();
  await page.locator(".row.active").getByText("Song 9999").waitFor();
  assert.ok((await rows.count()) < 60);
  assert.deepEqual(errors, []);
} finally {
  await browser.close();
}
