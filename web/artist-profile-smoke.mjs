import { chromium } from "playwright";
import assert from "node:assert/strict";
import { execFileSync } from "node:child_process";
import { join } from "node:path";
import { testLibrary } from "./test-library.mjs";
const { dir, password, prepare, boot, cleanup } = testLibrary();
let browser;
try {
  prepare();
  const fixture = [
    ["Орбита", "Океан", "Линия воды", "2023", "Ася"],
    ["Орбита feat. Лада", "Горизонт", "Северный свет", "2025", "Ася"],
    ["Ася", "Воздух", "Выше облаков", "2024", "Ася"],
    ["Ася", "", "Демо", "2022", ""],
    ["Лада", "Горизонт", "Утро", "2025", "Марк"],
    ["Орбита", "Океан", "Остров", "2023", "Марк"],
    ["Сигнал", "Спутник", "Космос", "2021", ""],
    ["Орбита", "Берег", "Штиль", "2024", ""],
    ["Орбита", "Берег", "Ветер", "2024", ""],
    ["Орбита", "Берег", "Шторм", "2024", ""],
  ];
  for (const [i, [artist, album, title, date, composer]] of fixture.entries()) {
    const tags = {
      artist,
      album,
      title,
      date,
      composer,
      genre: "Инди-поп",
      albumartist: album === "Горизонт" ? "Сборник" : artist,
      track: String(i + 1),
    };
    execFileSync("ffmpeg", [
      "-loglevel",
      "error",
      "-f",
      "lavfi",
      "-i",
      "anullsrc",
      "-t",
      "100",
      ...Object.entries(tags).flatMap(([k, v]) => ["-metadata", k + "=" + v]),
      join(dir, "music", i + ".flac"),
    ]);
  }
  const url = await boot();
  browser = await chromium.launch({ args: ["--mute-audio"] });
  const page = await browser.newPage({
    viewport: { width: 1280, height: 1000 },
  });
  page.setDefaultTimeout(6500);
  const errors = [];
  page.on("pageerror", (e) => errors.push(e.message));
  await page.goto(url);
  await page.getByPlaceholder("Пароль владельца").fill(password);
  await page.getByRole("button", { name: "Войти", exact: true }).click();
  await page
    .locator(".row .cover")
    .nth(Math.min(8, fixture.length) - 1)
    .waitFor();
  const lib = await (await page.request.get(url + "/api/tracks")).json();
  const track = lib.tracks.find((t) => t.title === "Остров");
  const res = await page.request.post(
    url + "/api/siftmesh/recordings/participants",
    {
      headers: { "x-sideb": "1" },
      data: {
        version: lib.recordingsVersion,
        id: track.id,
        edit: {
          kind: "group",
          artist: track.artists[0].key,
          names: ["Ася", "Кирилл"],
        },
      },
    },
  );
  assert.equal(res.status(), 204, await res.text());
  // The disposable server does not run audio inference. Supply a known
  // neighbourhood, including a guest on one of the group's own songs.
  const ids = ["Остров", "Северный свет", "Космос"].map(
    (title) => lib.tracks.find((t) => t.title === title).id,
  );
  const image = Buffer.from(
    "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAQAAAC1HAwCAAAAC0lEQVR42mNk+A8AAQUBAScY42YAAAAASUVORK5CYII=",
    "base64",
  );
  const cached = Buffer.from([255, 10, 1, 2]);
  await page.route("**/api/artist-profiles/1/*", (route) =>
    route.fulfill(
      route.request().headers().accept === "image/jxl"
        ? { contentType: "image/jxl", body: cached }
        : { contentType: "image/png", body: image },
    ),
  );
  await page.route("**/api/tracks*", async (route) => {
    const response = await route.fetch();
    const data = await response.json();
    if (new URL(route.request().url()).searchParams.get("profiles") === "0") {
      data.profiles = [
        {
          artist: track.artists[0].key,
          revision: 1,
          info: {
            id: "Q1",
            description: "Тестовая группа",
            details: {
              top: [{ key: "deezer:9", title: "Остров", duration: 100 }],
            },
            members: [{ name: "Из каталога" }],
            yandex: "123",
            photo: true,
            thumbSize: 512,
          },
        },
      ];
    }
    await route.fulfill({
      response,
      json: { ...data, index: { ...data.index, revision: "fixture" } },
    });
  });
  await page.route("**/api/lab", (route) =>
    route.fulfill({ json: { ids, rankings: { fixture: [[1, 2], [], []] } } }),
  );
  await page.reload();
  await page.getByText("Исполнители", { exact: true }).click();
  const dialog = page.getByRole("dialog");
  const button = (name) => dialog.getByRole("button", { name, exact: true });
  const heading = (name) =>
    dialog.getByRole("heading", { name, exact: true }).waitFor();
  const back = () => button("Назад").click();
  await page
    .locator(
      '.card-open[title="Орбита"] img[src="/api/artist-profiles/1/thumb.jxl"]',
    )
    .waitFor();
  await page
    .locator(".card")
    .filter({ has: page.getByText("Орбита", { exact: true }) })
    .locator(".card-open")
    .click();
  await heading("Орбита");
  await heading("Состав группы");
  await heading("Популярные треки");
  await heading("Сборники и фиты");
  const rows = dialog.locator(".artist-songs .artist-row");
  assert.equal(await rows.count(), 5);
  assert.equal(await rows.first().locator("b").innerText(), "Остров");
  assert.equal(
    await dialog.locator(".release-grid b").first().innerText(),
    "Берег",
  );
  await button("Следующие треки").click();
  assert.equal(await rows.count(), 1);
  const lastTitle = await rows.locator("b").innerText();
  await rows.click();
  const footer = page.locator("footer");
  await footer.getByText(lastTitle, { exact: true }).waitFor();
  await footer.getByRole("button", { name: "Пауза", exact: true }).waitFor();
  assert.ok(await footer.getByLabel("Далее", { exact: true }).isDisabled());
  await footer.getByLabel("Назад", { exact: true }).click();
  await footer.locator(".track-change.prev").waitFor();
  await footer.getByLabel("Далее", { exact: true }).click();
  await footer
    .locator(".track-change.next")
    .getByText(lastTitle, { exact: true })
    .waitFor();
  await footer.getByRole("button", { name: "Пауза", exact: true }).click();
  await footer.getByRole("button", { name: "Играть", exact: true }).waitFor();
  await button("Предыдущие треки").click();
  await button("Все 6").click();
  assert.equal(await rows.count(), 6);
  await button("Свернуть").click();
  if (process.env.SIDEB_PROFILE_SCREENSHOT) {
    await page.screenshot({
      path: process.env.SIDEB_PROFILE_SCREENSHOT,
      animations: "disabled",
    });
  }
  await dialog.getByText("Тестовая группа", { exact: true }).waitFor();
  assert.equal(await dialog.getByText(/Из каталога/).count(), 0);
  await dialog
    .locator('.artist-art img[src="/api/artist-profiles/1/thumb.jxl"]')
    .waitFor();
  const avatar = dialog.locator(".artist-art button");
  await avatar.click();
  await page
    .locator('.artist-full-photo[src="/api/artist-profiles/1/photo.jxl"]')
    .waitFor();
  await page.keyboard.press("Escape");
  await page.locator(".artist-full-photo").waitFor({ state: "detached" });
  await heading("Орбита");
  await dialog
    .locator('a[href="https://music.yandex.ru/artist/123"]')
    .waitFor();
  // Intercept publication completely. Even a synthetic test gallery must stay off the public DHT.
  const hash = "a".repeat(64);
  const publisher = "b".repeat(64);
  const uploads = [];
  await page.route("**/api/artist-photos**", (route) => {
    const req = route.request();
    if (req.method() === "GET")
      return route.fulfill({ contentType: "image/png", body: image });
    const params = new URL(req.url()).searchParams;
    uploads.push([
      params.get("kind"),
      params.get("previous"),
      params.get("authorized"),
      req.headers()["x-sideb"],
      req.postDataBuffer()?.length || 0,
    ]);
    if (params.get("kind") === "withdraw")
      return route.fulfill({ status: 204 });
    return route.fulfill({
      json: { hash, profile: { publisher, photos: ["0001.jxl"], members: [] } },
    });
  });
  const photos = dialog.locator(".artist-photos");
  await photos.locator("summary").click();
  await photos.getByText("Из Яндекс Музыки · только локально").waitFor();
  page.once("dialog", (d) => d.dismiss());
  await button("Опубликовать это фото").click();
  assert.equal(uploads.length, 0);
  page.once("dialog", (d) => d.accept());
  await button("Опубликовать это фото").click();
  await dialog
    .locator(`.artist-art img[src="/api/artist-photos/${hash}/0001.jxl"]`)
    .waitFor();
  await avatar.click();
  await page
    .locator(`.artist-full-photo[src="/api/artist-photos/${hash}/0001.jxl"]`)
    .waitFor();
  await page.getByRole("button", { name: "Закрыть фото" }).click();
  await page.locator(".artist-full-photo").waitFor({ state: "detached" });
  await photos.locator('input[type="file"]').setInputFiles({
    name: "portrait.png",
    mimeType: "image/png",
    buffer: image,
  });
  page.once("dialog", (d) => d.dismiss());
  await button("Опубликовать").click();
  assert.equal(uploads.length, 1);
  page.once("dialog", (d) => d.accept());
  await button("Опубликовать").click();
  await dialog
    .locator(`.artist-art img[src="/api/artist-photos/${hash}/0001.jxl"]`)
    .waitFor();
  await page.evaluate(() => {
    Object.defineProperty(navigator, "clipboard", {
      value: { writeText: async (text) => (window.copiedMagnet = text) },
    });
  });
  const copy = button("Копировать magnet с обновлениями");
  await copy.click();
  assert.equal(
    await page.evaluate(() => window.copiedMagnet),
    "magnet:?xs=urn:btpk:" + publisher,
  );
  page.once("dialog", (d) => d.accept());
  await button("Снять с раздачи").click();
  await photos.getByText(/Только локально/).waitFor();
  assert.equal(await copy.count(), 0);
  assert.deepEqual(uploads, [
    ["photo", null, "true", "1", cached.length],
    ["photo", hash, "true", "1", image.length],
    ["withdraw", hash, null, "1", 0],
  ]);
  await photos.locator("summary").click();
  await heading("Похожие исполнители");
  const solo = dialog
    .locator("section")
    .filter({ hasText: "Сольные работы участников" });
  await solo.locator("summary").click();
  await solo.locator(".artist-row").nth(1).waitFor();
  assert.equal(await solo.locator(".artist-row").count(), 2);
  await button("Сигнал").click();
  await heading("Сигнал");
  await back();
  await button("Кирилл").click();
  await heading("Кирилл");
  assert.equal(await button("Слушать").count(), 0);
  await back();
  await dialog
    .locator("section")
    .filter({ hasText: "Состав группы" })
    .getByText("Ася", { exact: true })
    .click();
  await heading("Группы");
  await heading("Без альбома");
  await dialog.locator("summary").filter({ hasText: "Как композитор" }).click();
  await dialog.locator("details[open] .artist-row").nth(2).waitFor();
  assert.equal(await dialog.locator("details[open] .artist-row").count(), 3);
  await button("Орбита").click();
  await heading("Орбита");
  await button("Лада").click();
  await heading("Лада");
  await dialog.locator("summary").filter({ hasText: "В гостях" }).click();
  await dialog
    .locator("details[open]")
    .getByText("Северный свет", { exact: true })
    .waitFor();
  await back();
  await dialog
    .locator(".release-grid")
    .getByText("Горизонт", { exact: true })
    .click();
  await heading("Горизонт");
  assert.equal(await dialog.locator(".result").count(), 2);
  await button("Орбита").click();
  await heading("Орбита");
  await back();
  await heading("Горизонт");
  await back();
  await heading("Орбита");
  await page.setViewportSize({ width: 390, height: 844 });
  await page.emulateMedia({ reducedMotion: "reduce" });
  assert.equal(
    await dialog
      .locator(".artist-songs")
      .evaluate((el) => getComputedStyle(el).animationName),
    "none",
  );
  await dialog.locator(".artist-partner summary").click();
  assert.ok(
    await dialog.evaluate((el) => el.scrollWidth <= el.clientWidth + 1),
  );
  await dialog.locator(".artist-partner .artist-row").click();
  await dialog.waitFor({ state: "hidden" });
  await page
    .locator("footer")
    .getByText("Северный свет", { exact: true })
    .waitFor();
  await page.setViewportSize({ width: 1280, height: 920 });
  await page
    .locator("footer")
    .getByRole("button", { name: "Лада", exact: true })
    .click();
  await heading("Лада");
  await heading("Совместные работы");
  assert.deepEqual(errors, []);
  console.log(
    "OK: band, membership, solo tracks, composer, guest, full album, navigation, mobile, sound neighbours, playback and player",
  );
} finally {
  await browser?.close();
  await cleanup();
}
