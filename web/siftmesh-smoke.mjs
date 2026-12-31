import { chromium } from "playwright";
import assert from "node:assert/strict";
const base = process.env.SIDEB_TEST_URL;
const browser = await chromium.launch();
try {
  const page = await browser.newPage({
    viewport: { width: 1080, height: 960 },
  });
  page.setDefaultTimeout(20000);
  const errors = [];
  page.on("pageerror", (e) => errors.push(e.message));
  assert.equal((await page.request.get(base + "/api/siftmesh")).status(), 401);
  await page.goto(base);
  await page
    .getByPlaceholder("Пароль владельца")
    .fill(process.env.SIDEB_PASSWORD);
  const click = (name) =>
    page.getByRole("button", { name, exact: true }).first().click();
  await click("Войти");
  // Keep the first status request pending. Local search must remain usable,
  // and a retry must reload the report without starting a library scan.
  let release;
  const pending = new Promise((resolve) => {
    release = resolve;
  });
  await page.route(
    "**/api/siftmesh",
    async (route) => {
      await pending;
      await route.abort().catch(() => {});
    },
    { times: 1 },
  );
  await click("SiftMesh");
  await page.getByText("Проверяем настройки сетевого поиска…").waitFor();
  await click("Поиск по треку и в сети");
  await page.getByRole("textbox", { name: "Трек для поиска" }).waitFor();
  await page.getByText(/SideB не ответил за 8 секунд/).waitFor();
  release();
  await click("Обновить статус");
  await page.getByRole("button", { name: "Найти запись" }).waitFor();
  await page.getByRole("button",{name:"Управление",exact:true}).click();
  await click("Настройки");
  await page.getByRole("link", { name: "Дубли" }).click();
  await page.getByRole("tab", { name: "Треки" }).click();
  const call = async (path, data) =>
    page.request.post(base + "/api/" + path, {
      data,
      headers: { "x-sideb": "1" },
    });
  assert.equal(
    (await page.request.post(base + "/api/siftmesh", { data: {} })).status(),
    403,
  );
  const scan = page.waitForResponse(
    (r) =>
      r.url() === base + "/api/siftmesh" && r.request().method() === "POST",
  );
  // The scheduler may finish the initial scan during the timeout test above.
  await page
    .getByRole("button", { name: /^Проверить (библиотеку|ещё раз)$/ })
    .click();
  assert.equal((await scan).status(), 202);
  await page.waitForFunction(async () => {
    const status = await (await fetch("/api/siftmesh")).json();
    return !status.running && status.pairs != null;
  });
  await page.getByText("Совпадение", { exact: true }).waitFor();
  const report = await (await page.request.get(base + "/api/siftmesh")).json();
  assert.equal(report.pairs.length, 1);
  const tracks = async () =>
    (await (await page.request.get(base + "/api/tracks")).json()).tracks;
  const target = (await tracks()).find((t) => t.title === "Севир");
  const snap = report.snapshots[target.id];
  assert.equal(
    (
      await call("siftmesh/apply", {
        id: target.id,
        snapshot: snap,
        fields: { album: "another" },
      })
    ).status(),
    400,
  );
  if (process.env.MESH_SHOT)
    await page.screenshot({ path: process.env.MESH_SHOT + "-wide.png" });
  const side = page.locator(".mesh-grid > div").filter({ hasText: "Севир" });
  await side.getByText("Сравнить поля").click();
  const dialog = page.getByRole("dialog");
  await dialog.getByRole("checkbox", { name: "Название" }).check();
  await click("Применить выбранное");
  await page.getByText("Правка сохранена в истории трека.").waitFor();
  const updated = (await tracks()).find((t) => t.id === target.id);
  assert.equal(updated.title, "Север");
  assert.equal(updated.album, "Коллекция");
  assert.equal(updated.source, "siftmesh");
  assert.equal(
    (
      await call("siftmesh/apply", {
        id: target.id,
        snapshot: snap,
        fields: { title: "old" },
      })
    ).status(),
    409,
  );
  await click("SiftMesh");
  await page.getByRole("textbox", { name: "Трек для поиска" }).click();
  await page.getByRole("option", { name: /Север/ }).first().click();
  await click("Найти запись");
  await page.getByText("Запись найдена").waitFor();
  await page.locator(".mesh-hit").getByText("Маяк — Север").waitFor();
  await click("Сравнить поля");
  await dialog.getByRole("checkbox", { name: "Исполнитель" }).check();
  await click("Применить выбранное");
  await page.waitForFunction(async () =>
    (await (await fetch("/api/tracks")).json()).tracks.some(
      (t) => t.artist === "Маяк",
    ),
  );
  await click("Похожие по звучанию");
  await page.getByText(/Косинус 1.000/).waitFor();
  await page.setViewportSize({ width: 375, height: 844 });
  await page.getByLabel("Поиск по сети").fill("Север");
  await page
    .locator(".mesh")
    .getByRole("button", { name: "Найти", exact: true })
    .click();
  await page.getByText("net-recording", { exact: true }).waitFor();
  assert(
    await page.evaluate(
      () => document.documentElement.scrollWidth <= innerWidth,
    ),
  );
  if (process.env.MESH_SHOT)
    await page.screenshot({
      path: process.env.MESH_SHOT + "-mobile.png",
      fullPage: true,
    });
  assert.deepEqual(errors, []);
  console.log(
    "SiftMesh UI: auth, duplicates, history, stale edit, reader, recognition, CLAP and text OK",
  );
} finally {
  await browser.close();
}
