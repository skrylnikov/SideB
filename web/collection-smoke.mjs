import { chromium } from "playwright";
import assert from "node:assert/strict";
const base = process.env.SIDEB_TEST_URL;
assert.ok(base?.startsWith("http://127.0.0.1:"));
const browser = await chromium.launch({ args: ["--mute-audio"] });
const errors = [];
async function open() {
  const page = await browser.newPage();
  page.setDefaultTimeout(6000);
  page.on("pageerror", (e) => {
    errors.push(e.message);
    console.error(e);
  });
  await page.goto(base);
  await page
    .getByPlaceholder("Пароль владельца")
    .fill(process.env.SIDEB_PASSWORD);
  await page.getByText("Войти").click();
  await page.locator(".row .cover").first().waitFor();
  return page;
}
try {
  const page = await open();
  const get = async (path) =>
    (await page.request.get(base + "/api/" + path)).json();
  const post = (path, data) =>
    page.request.post(base + "/api/" + path, {
      data,
      headers: { "x-sideb": "1" },
    });
  const button = (name, p = page) =>
    p.getByRole("button", { name, exact: true });
  for (const path of ["history?since=0", "playlists"])
    assert.equal((await fetch(base + "/api/" + path)).status, 401);
  const { tracks } = await get("tracks");
  assert.ok(tracks.every((t) => t.added > 0));
  await button("Добавить в очередь").first().click();
  await page.getByText("В плейлист", { exact: true }).click();
  await page.getByLabel("Название плейлиста").fill("Вечер");
  await button("Создать").click();
  await page.getByRole("dialog").waitFor({ state: "hidden" });
  const [original] = await get("playlists");
  assert.equal(original.content.items.length, 1);
  const other = await open();
  await button("Плейлисты", other).click();
  await button("Вечер", other).click();
  await button("Слушать · 1", other).click();
  await other.getByLabel("Пауза", { exact: true }).waitFor();
  await other.close();
  await page.locator(".row .flex").first().click();
  await page.locator('footer [aria-label="Очередь"]').click();
  await button("Сохранить очередь").click();
  await page.getByRole("dialog").getByText(/Вечер/).click();
  await page.getByRole("dialog").waitFor({ state: "hidden" });
  assert.equal((await get("playlists"))[0].content.items.length, 4);
  assert.equal((await post("playlists", original)).status(), 409);
  await button("Плейлисты").click();
  await button("Вечер").click();
  await button("Убрать из плейлиста").first().click();
  await button("Слушать · 3").waitFor();
  await button("Умный плейлист").click();
  await page.getByLabel("Название плейлиста").fill("Часто");
  await page.getByLabel("Прослушиваний от").fill("2");
  await page
    .getByRole("dialog")
    .getByText("Сохранить", { exact: true })
    .click();
  await button("Часто · авто").waitFor();
  assert.equal((await get("playlists"))[0].content.rules.plays, 2);
  const at = Date.now();
  const item = original.content.items[0];
  const events = ["heard", "finish"].map((kind) => ({
    id: kind,
    kind,
    at,
    year: new Date().getFullYear(),
    track: item.id,
    item,
    seconds: kind === "heard" ? 30 : 120,
  }));
  for (let i = 0; i < 2; i++)
    assert.equal((await post("listener", events)).status(), 204);
  const rows = await get("history?since=0");
  assert.equal(rows.length, 2);
  assert.equal(rows[0].item.title, item.title);
  assert.equal(
    (await get("history?since=0&before=" + at + "&seq=" + rows[0].seq)).length,
    1,
  );
  await button("Статистика").click();
  await page.locator(".report-hero").waitFor();
  assert.equal(await page.locator(".daily-bars span").count(), 30);
  await button("365 дней").click();
  assert.equal(await page.locator(".calendar span").count(), 365);
  await button("Тёмная тема").click();
  await page.locator('html[data-mantine-color-scheme="dark"]').waitFor();
  await button("Системная тема").click();
  await button("История").click();
  await page.locator(".personal-row .song-link").first().waitFor();
  assert.deepEqual(await page.locator(".personal-stats b").allTextContents(), [
    "2",
    "1",
    "1",
    "1",
  ]);
  await button("Итоги " + new Date(at).getFullYear()).click();
  assert.equal(await page.locator(".month-bars div").count(), 12);
  assert.ok(
    (await page.locator(".year-review").innerText()).includes(item.title),
  );
  await page.setViewportSize({ width: 375, height: 780 });
  assert.ok(
    await page.evaluate(
      () => document.documentElement.scrollWidth <= innerWidth,
    ),
  );
  await page.getByPlaceholder("Поиск по библиотеке").fill("нет совпадения");
  assert.equal(await page.locator(".personal-row .song-link").count(), 0);
  await page.getByPlaceholder("Поиск по библиотеке").fill("");
  await page.locator(".personal-row .song-link").first().click();
  await page.getByLabel("Запоминать даты", { exact: true }).uncheck();
  await page.waitForFunction(
    () =>
      !Object.keys(localStorage).some((k) => k.startsWith("sideb.pending.")),
  );
  await post("listener", [{ ...events[0], id: "private" }]);
  assert.equal((await get("history?since=0")).length, 2);
  page.once("dialog", (d) => d.accept());
  await button("Очистить даты").click();
  await page.getByText("За этот период записей нет.").waitFor();
  assert.equal((await get("history?since=0")).length, 0);
  assert.equal((await get("listener")).profile.taste[item.id].plays, 1);
  assert.equal((await get("playlists")).length, 2);
  assert.deepEqual(errors, []);
  console.log("Collection smoke passed");
} finally {
  await browser.close();
}
