import { chromium } from "playwright";
import { preview } from "vite";
import assert from "node:assert/strict";

const server = await preview({
  preview: { host: "127.0.0.1", port: 39841, strictPort: true },
});
const browser = await chromium.launch();
try {
  const page = await browser.newPage({
    viewport: { width: 1220, height: 900 },
  });
  page.setDefaultTimeout(5000);
  const errors = [];
  page.on("pageerror", (e) => {
    errors.push(e.message);
    console.error(e);
  });
  const jobs = Array.from({ length: 500 }, (_, i) => ({
    id: String(i),
    name: i === 0 ? "Полярный круг — Антология · 2012–2025" : "Альбом " + i,
    progress: i < 2 ? 25 : i < 4 ? 0 : 100,
    format: "FLAC",
    quality: "24 бит",
    status: i < 3 ? "active" : i === 3 ? "queued" : "done",
    transfer:
      i < 2
        ? {
            phase: "transfer",
            verified: 104857600,
            total: 419430400,
            down: 1048576,
            up: 2048,
            peers: 9,
            seeds: 3,
            idle: 0,
          }
        : i === 2
          ? { phase: "metadata", attempt: 2 }
          : null,
  }));
  jobs[3].attempt = 2;
  let reads = 0;
  await page.route("**/api/**", (route) => {
    const path = new URL(route.request().url()).pathname;
    if (path === "/api/jobs/0/pause") {
      jobs[0].status = "paused";
      jobs[0].transfer = null;
      return route.fulfill({ status: 204 });
    }
    if (path === "/api/jobs/uploads")
      return route.fulfill({
        json: {
          albums: 6,
          peers: 3,
          incoming: 2,
          up: 4096,
          requests: 17,
          bytes: 1024,
        },
      });
    if (path === "/api/jobs") reads++;
    return route.fulfill({
      json:
        path === "/api/jobs"
          ? jobs
          : path === "/api/tracks"
            ? { version: 1, tracks: [], scan: "" }
            : {},
    });
  });
  let downloadsLoaded = false;
  page.on("request", (request) => {
    if (request.url().includes("/assets/Downloads-")) downloadsLoaded = true;
  });
  await page.route("**/assets/Operations-*.js", (route) => route.abort());
  await page.goto(server.resolvedUrls.local[0]);
  assert.equal(downloadsLoaded, false);
  await page.getByRole("button", { name: "Загрузки", exact: true }).click();
  await page.getByText("Попытка 2", { exact: true }).waitFor();
  assert.equal(downloadsLoaded, true);
  await page.getByText("Получение метаданных", { exact: true }).waitFor();
  await page.getByText("Следующая попытка 2").waitFor();
  await page.getByText("Отдача 4 КиБ/с").waitFor();
  await page.getByText("Пиров 3 · входящих 2").waitFor();
  assert.deepEqual(await page.locator(".dl-summary strong").allTextContents(), [
    "2 МиБ/с",
    "4 КиБ/с",
    "18",
    "6",
  ]);
  assert.ok((await page.locator(".dl-row").count()) < 50);
  await page.screenshot({ path: "/private/tmp/sideb-downloads.png" });
  const list = page.locator(".dl-list");
  await list.evaluate((el) => (el.scrollTop = el.scrollHeight));
  await page.getByText("Альбом 499", { exact: true }).waitFor();
  const before = reads;
  await page.waitForResponse((r) => r.url().endsWith("/api/jobs"));
  assert.ok(reads > before);
  await page.getByText("Альбом 499", { exact: true }).waitFor();
  await page.getByRole("button", { name: /Активные/ }).click();
  await page.getByRole("button", { name: /Пауза · Полярный/ }).click();
  await page
    .locator(".dl-summary")
    .getByText("1 МиБ/с", { exact: true })
    .waitFor();
  assert.equal(
    await page.locator(".dl-summary strong").first().innerText(),
    "1 МиБ/с",
  );
  await page.setViewportSize({ width: 375, height: 812 });
  await page.getByRole("button", { name: /Все 500/ }).click();
  await page.getByText("Попытка 2", { exact: true }).waitFor();
  await page.screenshot({ path: "/private/tmp/sideb-downloads-mobile.png" });
  assert.ok(
    await page.evaluate(
      () => document.documentElement.scrollWidth <= innerWidth,
    ),
  );
  await page.setViewportSize({ width: 1220, height: 900 });
  const button = (name) => page.getByRole("button", { name, exact: true });
  await button("Управление").click();
  await button("Операции").click();
  await page
    .getByRole("alert")
    .filter({ hasText: "Не удалось загрузить раздел" })
    .waitFor();
  await button("Загрузки").click();
  await page.locator(".dl-summary").waitFor();
  assert.deepEqual(errors, []);
} finally {
  await browser.close();
  await server.close();
}
