import { engine } from "./src/engine.ts";
import { chromium } from "playwright";
import assert from "node:assert/strict";
const base = process.env.SIDEB_TEST_URL;
assert.ok(base.startsWith("http://127.0.0.1:"));
const browser = await chromium.launch({ args: ["--mute-audio"] });
try {
  const page = await browser.newPage({ viewport: { width: 375, height: 790 } });
  page.setDefaultTimeout(7500);
  const errors = [];
  const wasm = [];
  page.on("request", (request) => {
    if (new URL(request.url()).pathname.endsWith(".wasm"))
      wasm.push(request.url());
  });
  page.on("pageerror", (e) => errors.push(e.message));
  const button = (name) => page.getByRole("button", { name, exact: true });
  await page.addInitScript(() => {
    window.Worker = class extends Worker {
      constructor(...args) {
        super(...args);
        this.addEventListener("message", ({ data }) => {
          if (data?.picks?.length) window.wavePicks = data.picks;
        });
      }
    };
  });
  await page.route("**/api/siftmesh/albums", (route) =>
    route.fulfill({ json: { enabled: true, shares: {} } }),
  );
  const remote = {
    id: "nas-" + "1".repeat(32),
    artist: "SideB",
    album: "Fixture",
    title: "Network pick",
    origin: "Synology",
    meshVersion: "a".repeat(64) + "-1",
  };
  await page.route("**/api/siftmesh/wave/*", (route) =>
    route.fulfill({ json: { order: [remote.id], remote: [remote] } }),
  );
  await page.route("**/api/siftmesh/audio/**", (route) =>
    route.fulfill({ status: 204 }),
  );
  await page.goto(base);
  await page
    .getByPlaceholder("Пароль владельца")
    .fill(process.env.SIDEB_PASSWORD);
  await page.getByText("Войти").click();
  await page.locator(".row .cover").first().waitFor();
  async function profile() {
    await page.waitForFunction(
      () =>
        !Object.keys(localStorage).some((k) => k.startsWith("sideb.pending.")),
    );
    return (await (await page.request.get(base + "/api/listener")).json())
      .profile;
  }
  const { tracks } = await (
    await page.request.get(base + "/api/tracks")
  ).json();
  for (const skips of [0, 1, 2]) {
    const recent = tracks.slice(0, skips);
    const options = {
      mode: 0,
      seed: 42,
      limit: 3,
      change: skips === 2,
      skipped: recent.map((t) => t.recording || t.id),
    };
    const expected = engine(0, {
      ...options,
      tracks,
      recent,
      profile: await profile(),
    });
    const reply = await page.request.post(base + "/api/recommendations", {
      headers: { "x-sideb": "1" },
      data: { ...options, recent: recent.map((t) => t.id) },
    });
    assert.equal(reply.status(), 200);
    const picks = await reply.json();
    assert.ok(picks.length > 0);
    assert.deepEqual(
      picks,
      expected.map(({ index, ...pick }) => ({
        ...pick,
        id: tracks[index].id,
      })),
    );
  }
  await page.getByRole("button", { name: "Настройки волны" }).click();
  const mesh = page
    .locator(".station-links button")
    .filter({ hasText: "SiftMesh" });
  await mesh.click();
  await page.locator(".wave-controls summary").click();
  await page.getByLabel("Доля открытий", { exact: true }).fill("75");
  await page.getByLabel("Контекст", { exact: true }).selectOption("work");
  await button("Слушать").click();
  await button("Пауза волны").waitFor();
  await page.waitForFunction(() => window.wavePicks?.length === 2);
  assert.equal(
    wasm.length,
    1,
    "The UI and wave worker share a single engine download",
  );
  await button("Нравится").click();
  assert.equal((await profile()).contexts.work.count, 1);
  await button("Меньше исполнителя").click();
  assert.equal(Object.keys((await profile()).lessArtists).length, 1);
  await button("Больше такого звучания").click();
  await button("Не сейчас").click();
  assert.equal((await profile()).model.count, 1);
  await button("Не включать неделю").click();
  const saved = await profile();
  assert.ok(
    Object.values(saved.taste).some((t) => t.snoozedUntil > Date.now()),
  );
  assert.equal(saved.model.count, 1);
  assert.ok(
    await page.evaluate(
      () => document.documentElement.scrollWidth <= innerWidth,
    ),
  );
  await page.reload();
  await page.getByRole("button", { name: "Настройки волны" }).click();
  await page.locator(".wave-controls summary").click();
  assert.equal(
    await page.getByLabel("Контекст", { exact: true }).inputValue(),
    "work",
  );
  assert.equal(
    await page.getByLabel("Доля открытий", { exact: true }).inputValue(),
    "75",
  );
  await page
    .locator(".wave-controls")
    .getByRole("button", { name: "Отменить", exact: true })
    .click();
  await button("Вернуть").click();
  const restored = await profile();
  assert.equal(Object.keys(restored.lessArtists).length, 0);
  assert.ok(!Object.values(restored.taste).some((t) => t.snoozedUntil));
  await button("Режим волны").click();
  await page.getByRole("menuitem", { name: "Незнакомое", exact: true }).click();
  await mesh.click();
  const next = page.locator(".mesh-next").filter({ hasText: remote.title });
  await next.waitFor();
  await mesh.click();
  await next.waitFor({ state: "hidden" });
  await page.locator(".wave-controls a").click();
  await page.getByText("Сравнение подборок", { exact: true }).waitFor();
  assert.deepEqual(errors, []);
  console.log("Wave controls passed");
} finally {
  await browser.close();
}
