import { chromium } from "playwright";
import assert from "node:assert/strict";
import { execFileSync } from "node:child_process";
import { DatabaseSync } from "node:sqlite";
import { join } from "node:path";
import { testLibrary } from "./test-library.mjs";

const { dir, password, prepare, boot, cleanup } = testLibrary();
let browser;
try {
  prepare();
  const album = "1+1=11",
    artist = "Космонавтов Нет";
  for (const [i, name] of [artist, artist + " Feat. Lil"].entries()) {
    execFileSync("ffmpeg", [
      "-loglevel",
      "error",
      "-f",
      "lavfi",
      "-i",
      "anullsrc",
      "-t",
      "10",
      "-metadata",
      "artist=" + name,
      "-metadata",
      "album=" + album,
      "-metadata",
      "title=Track " + i,
      "-metadata",
      "track=" + (i + 1),
      join(dir, "music", i + ".flac"),
    ]);
  }
  const url = await boot();
  browser = await chromium.launch();
  const page = await browser.newPage();
  page.setDefaultTimeout(7000);
  page.on("pageerror", console.error);
  await page.goto(url);
  await page.getByPlaceholder("Пароль владельца").fill(password);
  await page.getByRole("button", { name: "Войти", exact: true }).click();
  await page.getByRole("button", { name: "Альбомы", exact: true }).click();
  await page.locator(".card-menu").click();
  await page.getByText(/2 трека/).waitFor();
  await page.keyboard.press("Escape");
  const db = new DatabaseSync(join(dir, "data", "sideb.db"));
  const choice = {
    release: "deezer:42",
    album,
    albumArtist: artist,
    count: 2,
    date: "2020",
  };
  db.prepare(
    "INSERT OR REPLACE INTO album_checks(album_key,signature,status,details) SELECT album_key,'fixture','review',? FROM catalog_files LIMIT 1",
  ).run(
    JSON.stringify([
      { source: "deezer", reason: "ambiguous", choices: [choice] },
    ]),
  );
  db.exec("UPDATE catalog_state SET version=version+1");
  db.close();
  await page.route("**/api/enrichment", (r) =>
    r.fulfill({
      json: { enabled: false, sources: ["deezer", "itunes"], paused: [] },
    }),
  );
  await page.route("**/api/search/release?*", (r) =>
    r.fulfill({
      json: [
        {
          ...choice,
          tracks: [artist, artist + " Feat. Lil"].map((artist, i) => ({
            artist,
            title: "Track " + i,
            track: String(i + 1),
            disc: "1",
            seconds: 10,
            recording: "deezer:" + (100 + i),
          })),
        },
      ],
    }),
  );
  await page.route("**/api/search/releases?source=itunes&*", (r) =>
    r.fulfill({ json: [] }),
  );
  await page.reload();
  await page.getByRole("button",{name:"Управление",exact:true}).click();
  await page.getByRole("button", { name: "Метаданные", exact: true }).click();
  await page.getByText(/Не удалось выбрать одно издание/).waitFor();
  await page.getByText("Поиск по каталогам").click();
  await page.getByLabel("Источник метаданных").selectOption("itunes");
  await page.getByRole("button", { name: "Найти", exact: true }).click();
  await page.getByText("Издания не найдены").waitFor();
  await page.keyboard.press("Escape");
  await page.getByText(/Сверить ·/).click();
  const pairs = page.locator(".pair");
  await pairs.nth(1).locator("select").selectOption("-1");
  await page.getByText("Пропущено · 1").click();
  assert.equal(await pairs.count(), 1);
  await page
    .locator(".pair.skipped")
    .getByText("Track 1", { exact: true })
    .waitFor();
  await page.getByText("Применить · 1").waitFor();
  assert.ok(await pairs.locator('option[value="0"]').isDisabled());
  await pairs.locator("select").selectOption("1");
  await page.getByText("Все треки сопоставлены").waitFor();
  await page.getByText("Все · 2").click();
  assert.deepEqual(
    await pairs
      .locator("select")
      .evaluateAll((nodes) => nodes.map((el) => el.value)),
    ["0", "1"],
  );
  await page.getByText("Применить · 2").click();
  await page.getByText("Нет альбомов для проверки").waitFor();
  await page.reload();
  await page.getByText("Нет альбомов для проверки").waitFor();
  const { tracks } = await (await page.request.get(url + "/api/tracks")).json();
  assert.deepEqual(
    tracks.map((t) => t.release),
    [choice.release, choice.release],
  );
  console.log("Metadata review OK");
} finally {
  await browser?.close();
  await cleanup();
}
