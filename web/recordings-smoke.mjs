import { chromium } from "playwright";
import assert from "node:assert/strict";
import { execFileSync } from "node:child_process";
import { join } from "node:path";
import { testLibrary } from "./test-library.mjs";
const { dir, password, prepare, boot, stop, cleanup } = testLibrary();
let browser;
try {
  prepare();
  for (const [name, album, title] of [
    ["a", "Single", "Test"],
    ["b", "Deluxe", "Test"],
    ["c", "", "Test Live"],
  ]) {
    execFileSync("ffmpeg", [
      "-loglevel",
      "error",
      "-f",
      "lavfi",
      "-i",
      "anullsrc",
      "-t",
      "12",
      "-metadata",
      "artist=" + (name === "c" ? "Solo feat. Guest" : "Group"),
      "-metadata",
      "composer=" + (name === "b" ? "Анна;Олег" : "Илья"),
      "-metadata",
      "album=" + album,
      "-metadata",
      "title=" + title,
      "-metadata",
      "musicbrainz_trackid=cd224c97-162e-4e56-8040-999fcbf0b22a",
      join(dir, "music", name + ".flac"),
    ]);
  }
  const url = await boot();
  browser = await chromium.launch();
  const page = await browser.newPage();
  page.setDefaultTimeout(12000);
  const errors = [];
  page.on("pageerror", (e) => errors.push(e.message));
  page.on("response", async (response) => {
    if (
      response.status() >= 400 &&
      response.url().includes("/api/siftmesh/recordings/") &&
      response.status() !== 401
    )
      console.error(
        response.url(),
        response.status(),
        await response.text().catch(() => ""),
      );
  });
  const button = (name, scope = page) =>
    scope.getByRole("button", { name, exact: true });
  const login = async (base) => {
    await page.goto(base);
    await page.getByPlaceholder("Пароль владельца").fill(password);
    await button("Войти").click();
    await page.locator(".row .cover").first().waitFor();
  };
  const post = (path, data) =>
    page.request.post(url + "/api/" + path, {
      data,
      headers: { "x-sideb": "1" },
    });
  assert.equal((await post("siftmesh/recordings", { q: "" })).status(), 401);
  assert.equal(
    (
      await post("siftmesh/recordings/match", {
        left: "a",
        right: "b",
        version: 0,
        choice: "same",
      })
    ).status(),
    401,
  );
  assert.equal(
    (
      await post("siftmesh/recordings/participants", {
        version: 0,
        id: "a",
        edit: { kind: "track", performers: null, composers: null },
      })
    ).status(),
    401,
  );
  await login(url);
  assert.equal(
    (await post("siftmesh/recordings", { q: "я".repeat(257) })).status(),
    400,
  );
  await button("SiftMesh").click();
  await button("Записи").click();
  const pane = page.locator(".recordings");
  await pane.getByText(/Записей 2 · файлов 3/).waitFor();
  assert.equal(await pane.locator("article").count(), 2);
  const query = page.getByPlaceholder("Поиск по библиотеке");
  await page.getByLabel("Только с вариантами").check();
  await query.fill("Deluxe");
  const primary = pane.locator("article > .recording-file");
  await primary.getByText(/Deluxe/).waitFor();
  const participants = page.getByRole("dialog");
  await primary.getByText("Анна", { exact: false }).waitFor();
  await button("Участники", primary).click();
  assert.equal(
    await participants.getByLabel("Композиторы", { exact: true }).inputValue(),
    "Анна\nОлег",
  );
  await participants
    .getByLabel("Приглашённые исполнители (feat.)")
    .fill("Ирина");
  await participants.getByLabel("Композиторы", { exact: true }).fill("Анна");
  await button("Сохранить участников", participants).click();
  await participants.waitFor({ state: "hidden" });
  await primary.getByText(/Ирина/).waitFor();
  await button("Участники", primary).click();
  await participants.getByText("Состав группы", { exact: true }).click();
  await participants.getByLabel("Участники группы").fill("Виктор");
  await button("Сохранить состав", participants).click();
  await participants.waitFor({ state: "hidden" });
  await primary.getByText(/Виктор/).waitFor();
  await primary.getByText(/Ирина/).click();
  const roleFilter = pane.getByRole("textbox", { name: "Роль", exact: true });
  await roleFilter.click();
  await page.getByRole("option", { name: "Композитор", exact: true }).click();
  await pane.getByText(/Записей не найдено/).waitFor();
  await roleFilter.click();
  await page
    .getByRole("option", { name: "Приглашённый исполнитель", exact: true })
    .click();
  await primary.getByText(/Ирина/).waitFor();
  await pane.getByRole("textbox", { name: "Участник", exact: true }).waitFor();
  await pane.getByLabel("Совместные треки").check();
  await query.fill("Single");
  await pane.getByText(/Записей не найдено/).waitFor();
  await button("Сбросить роли", pane).click();
  await primary.getByText(/Single/).waitFor();
  await query.fill("Deluxe");
  await primary.getByText(/Deluxe/).waitFor();
  const searchCredits = async (data) =>
    (await (await post("siftmesh/recordings", { q: "", ...data })).json())
      .groups;
  assert.equal(
    (await searchCredits({ q: "Виктор", role: "member" })).length,
    1,
  );
  assert.equal(
    (await searchCredits({ role: "main", participant: "name:виктор" })).length,
    0,
  );
  assert.equal(
    (await searchCredits({ q: "Guest", role: "featured", collaboration: true }))
      .length,
    1,
  );
  assert.equal(
    (
      await searchCredits({
        q: "Single",
        role: "composer",
        participant: "name:анна",
      })
    ).length,
    0,
  );
  assert.equal((await searchCredits({ q: "Анна" })).length, 1);
  await pane.locator("summary").click();
  const other = pane.locator("details .recording-file");
  await other.getByText(/Single/).waitFor();
  if (process.env.SIDEB_TEST_SCREENSHOT) {
    await page.locator("section.mesh").screenshot({
      path: process.env.SIDEB_TEST_SCREENSHOT,
      animations: "disabled",
    });
  }
  await other.locator(".mesh-song").click();
  await page.getByLabel("Пауза", { exact: true }).waitFor();
  await button("В плейлист", other).click();
  await page.getByLabel("Название плейлиста").fill("Выбор издания");
  await button("Создать").click();
  await page.getByRole("dialog").waitFor({ state: "hidden" });
  const tracks = (await (await page.request.get(url + "/api/tracks")).json())
    .tracks;
  const single = tracks.find((t) => t.album === "Single").id;
  const saved = async (base) =>
    (await (await page.request.get(base + "/api/playlists")).json())[0].content
      .items[0].id;
  assert.equal(await saved(url), single);
  const deluxe = tracks.find((t) => t.album === "Deluxe").id;
  const dialog = page.getByRole("dialog");
  const pair = async (choice, count) => {
    await button("Сопоставить", primary).click();
    await button(choice, dialog).click();
    await dialog.waitFor({ state: "hidden" });
    await pane
      .getByText("Записей " + count + " · файлов 3", { exact: false })
      .waitFor();
  };
  await page.getByLabel("Только с вариантами").uncheck();
  await pair("Разные записи", 3);
  await pair("Одна запись", 2);
  await pair("Вернуть авто", 2);
  await page.getByLabel("Только с вариантами").check();
  await button("Изменить", primary).click();
  await dialog.getByLabel("Название", { exact: true }).fill("Renamed");
  await button("Сохранить", dialog).click();
  await dialog.waitFor({ state: "hidden" });
  await pane.getByText(/Записей 3 · файлов 3/).waitFor();
  assert.equal(await page.getByLabel("Только с вариантами").isChecked(), true);
  await page.getByLabel("Только с вариантами").uncheck();
  await query.fill("Renamed");
  await pane.getByText(/Group — Renamed/).waitFor();
  await page.setViewportSize({ width: 390, height: 844 });
  assert.equal(
    await pane.evaluate((e) => e.scrollWidth <= e.clientWidth),
    true,
  );
  await page.setViewportSize({ width: 1200, height: 850 });
  await button("Изменить", primary).click();
  const field = dialog.locator(".metadata-field").first();
  await field.getByText("Вручную · закреплено").waitFor();
  await field.locator("summary").click();
  if (process.env.SIDEB_OWNER_SCREENSHOT)
    await dialog.screenshot({
      path: process.env.SIDEB_OWNER_SCREENSHOT,
      animations: "disabled",
    });
  await button("Вернуть авто", field).click();
  assert.equal(
    await dialog.getByLabel("Название", { exact: true }).inputValue(),
    "Test",
  );
  await button("Сохранить", dialog).click();
  await dialog.waitFor({ state: "hidden" });
  await pane.getByText(/Записей 2 · файлов 3/).waitFor();
  await query.fill("Deluxe");
  await primary.getByText(/Deluxe/).waitFor();
  await button("Изменить", primary).click();
  await dialog.getByLabel("Название", { exact: true }).fill("Renamed");
  await button("Сохранить", dialog).click();
  await dialog.waitFor({ state: "hidden" });
  await pane.getByText(/Записей 3 · файлов 3/).waitFor();
  await button("Сопоставить", primary).click();
  await dialog.getByRole("textbox", { name: "Второй файл" }).click();
  await dialog.getByRole("textbox", { name: "Второй файл" }).fill("Single");
  await page.locator('[role="option"]').filter({ hasText: "Single" }).click();
  await button("Одна запись", dialog).click();
  await dialog.waitFor({ state: "hidden" });
  await pane.getByText(/Записей 2 · файлов 3/).waitFor();
  // Same path, fresh tags. The title is pinned, the genre must follow the file.
  execFileSync("ffmpeg", [
    "-loglevel",
    "error",
    "-y",
    "-f",
    "lavfi",
    "-i",
    "anullsrc",
    "-t",
    "12",
    "-metadata",
    "artist=Group",
    "-metadata",
    "album=Deluxe",
    "-metadata",
    "title=Updated",
    "-metadata",
    "genre=Rescan",
    join(dir, "music", "b.flac"),
  ]);
  assert.equal((await post("scan", {})).status(), 202);
  await page.waitForFunction(
    async (id) =>
      (await (await fetch("/api/tracks")).json()).tracks.some(
        (t) => t.id === id && t.title === "Renamed" && t.genre === "Rescan",
      ),
    deluxe,
  );
  await stop();
  const fresh = await boot();
  await page.context().clearCookies();
  await page.setViewportSize({ width: 1200, height: 800 });
  await login(fresh);
  assert.equal(await saved(fresh), single);
  const updated = await page.request.post(fresh + "/api/siftmesh/recordings", {
    headers: { "x-sideb": "1" },
    data: { q: "Deluxe" },
  });
  const result = await updated.json();
  assert.deepEqual(result.groups, [[deluxe, single]]);
  assert.equal(result.matches.length, 1);
  for (const [role, name] of [
    ["featured", "ирина"],
    ["composer", "анна"],
    ["member", "виктор"],
  ]) {
    const response = await page.request.post(
      fresh + "/api/siftmesh/recordings",
      {
        headers: { "x-sideb": "1" },
        data: {
          q: "Deluxe",
          role,
          participant: "name:" + name,
          collaboration: true,
        },
      },
    );
    assert.deepEqual((await response.json()).groups, [[deluxe, single]]);
  }
  for (const q of ["Renamed", "Test Single"]) {
    const hits = await page.request.post(fresh + "/api/siftmesh/recordings", {
      headers: { "x-sideb": "1" },
      data: { q, multiple: true },
    });
    assert.deepEqual(
      (await hits.json()).groups.map((g) => g.sort()),
      [[deluxe, single].sort()],
    );
  }
  const versions = await (
    await page.request.get(fresh + "/api/tracks/" + deluxe)
  ).json();
  assert.equal(versions[0].fields.title, "Renamed");
  assert.equal(versions[0].provenance.title.automatic, "Updated");
  assert.equal(versions[0].provenance.genre.source, "file");
  assert.equal(versions[0].provenance.title.source, "manual");
  const clear = await page.request.post(
    fresh + "/api/siftmesh/recordings/match",
    {
      headers: { "x-sideb": "1" },
      data: {
        left: single,
        right: deluxe,
        version: result.version,
        choice: "auto",
      },
    },
  );
  assert.equal(clear.status(), 204);
  const split = await page.request.post(fresh + "/api/siftmesh/recordings", {
    headers: { "x-sideb": "1" },
    data: { q: "Renamed" },
  });
  assert.deepEqual((await split.json()).groups, [[deluxe]]);
  assert.deepEqual(errors, []);
  console.log(
    "OK: auth, credits, collaboration, composers, members, role and edition filters, groups, edition search, playback, exact playlist ID, split, merge, field history, unlock, rescan, mobile width and restart",
  );
} finally {
  await browser?.close();
  await cleanup();
}
