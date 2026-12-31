import assert from "node:assert/strict";
import { preview } from "vite";
import { chromium } from "playwright";

const server = await preview({
  preview: { host: "127.0.0.1", port: 39854, strictPort: true },
});
const browser = await chromium.launch();
try {
  const page = await browser.newPage({
    viewport: { width: 1120, height: 840 },
  });
  page.setDefaultTimeout(5000);
  const errors = [];
  page.on("pageerror", (e) => errors.push(e.message));
  const sources = ["first", "second", "third"].map((id, i) => ({
    id,
    number: i + 1,
    download: i > 0,
    date: "2023",
    format: "flac",
    release: "",
    tracks: [
      { id, track: "01", title: "Первый трек", duration: 221 },
      { id: id + "2", track: "02", title: "Второй трек", duration: 185 },
    ],
  }));
  const group = {
    id: "set",
    artist: "Хадн дадн",
    album: "Ностальгия",
    merged: true,
    exact: true,
    compatible: true,
    compact: true,
    preferred: "first",
    sources,
  };
  let version = 1;
  await page.route("**/api/**", (route) => {
    const request = route.request(),
      path = new URL(request.url()).pathname;
    if (path === "/api/siftmesh")
      return route.fulfill({
        json: { running: false, engine: true, audio: true },
      });
    if (path === "/api/copies") {
      if (request.method() === "POST") {
        const body = request.postDataJSON();
        assert.equal(body.cluster, "set");
        group.merged = !body.split;
        group.preferred = body.preferred;
        version++;
        return route.fulfill({ status: 204 });
      }
      return route.fulfill({ json: [group] });
    }
    if (path === "/api/copies/compact") throw Error("cancel must not post");
    return route.fulfill({
      json: path === "/api/tracks" ? { version, scan: "", tracks: [] } : {},
    });
  });
  await page.goto(server.resolvedUrls.local[0]);
  const button = (name) => page.getByRole("button", { name, exact: true });
  assert.equal(await button("Дубли").count(), 0);
  await page.getByRole("button",{name:"Управление",exact:true}).click();
  await button("Настройки").click();
  await page.getByRole("link", { name: "Дубли", exact: true }).click();
  await page.waitForURL("**/#settings/duplicates");
  await page.reload();
  await page.locator(".copy-group summary").click();
  await button("Сделать основной").first().click();
  await page
    .locator(".copy-sources article")
    .nth(1)
    .getByText("Основная копия")
    .waitFor();
  await button("Сэкономить место в загрузках").click();
  await button("Показать отдельно").click();
  await button("Объединить с этой копией").first().click();
  await page
    .locator(".copy-sources article")
    .first()
    .getByText("Основная копия")
    .waitFor();
  for (const width of [1120, 390]) {
    await page.setViewportSize({ width, height: 840 });
    await page.screenshot({
      path: "/private/tmp/sideb-copies-" + width + ".png",
      fullPage: true,
    });
    assert.ok(
      await page
        .locator(".copies")
        .evaluate((el) => el.scrollWidth <= el.clientWidth + 1),
    );
  }
  await page.getByLabel("Поиск дублей").fill("другая группа");
  await page.getByText("В этой выборке дублей нет.").waitFor();
  await page.getByRole("tab", { name: "Треки" }).click();
  await button("Проверить библиотеку").waitFor();
  await page.getByRole("tab", { name: "Альбомы" }).click();
  await page.locator(".copy-group summary").waitFor();
  assert.deepEqual(errors, []);
} finally {
  await browser.close();
  await server.close();
}
