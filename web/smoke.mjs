import { chromium } from "playwright";
import assert from "node:assert/strict";
const base = process.env.SIDEB_TEST_URL || "http://127.0.0.1:39761";
const browser = await chromium.launch({ args: ["--mute-audio"] });
try {
  const page = await browser.newPage();
  page.setDefaultTimeout(10000);
  page.on("pageerror", console.error);
  await page.addInitScript(() => {
    const BrowserAudio = window.Audio;
    window.Audio = class extends BrowserAudio {
      constructor(...args) {
        super(...args);
        window.media = this;
      }
    };
    const connect = AudioNode.prototype.connect;
    AudioNode.prototype.connect = function (destination, ...args) {
      if (destination instanceof AudioDestinationNode) {
        window.stylusGain = this;
        const meter = this.context.createAnalyser();
        connect.call(this, meter);
        window.meter = meter;
      }
      return connect.call(this, destination, ...args);
    };
  });
  await page.goto(base);
  await page
    .getByPlaceholder("Пароль владельца")
    .fill(process.env.SIDEB_PASSWORD);
  await page.getByText("Войти").click();
  await page.locator(".row .cover").first().waitFor();
  const profile = async () => {
    await page.waitForFunction(
      () =>
        !Object.keys(localStorage).some(
          (k) => k.startsWith("sideb.pending.") || k === "sideb.import",
        ),
    );
    return (await (await page.request.get(base + "/api/listener")).json())
      .profile;
  };
  assert.equal((await fetch(base + "/api/listener")).status, 401);
  const tracks = (await (await page.request.get(base + "/api/tracks")).json())
    .tracks;
  assert.equal(tracks.length, 3);
  for (const t of tracks) {
    const url = base + "/api/tracks/" + t.id + "/audio";
    assert.equal((await fetch(url)).status, 401);
    assert.equal(
      (
        await page.request.get(url, { headers: { Range: "bytes=0-31" } })
      ).status(),
      206,
    );
    await page
      .locator(".row")
      .getByText(t.title, { exact: true })
      .first()
      .click();
    await page.getByLabel("Пауза", { exact: true }).waitFor();
    await page.waitForFunction(
      () => Number(document.querySelector("input[type=range]").value) > 0.1,
    );
    console.log(t.format, "OK");
  }
  for (let tries = 0; tries < 40; tries++) {
    const snapshot = await (
      await page.request.get(base + "/api/tracks")
    ).json();
    if (
      snapshot.tracks.length === 3 &&
      snapshot.tracks.every((t) => typeof t.energy === "number")
    ) {
      console.log("energy analysis OK", snapshot.version);
      break;
    }
    if (tries === 39)
      throw Error(
        JSON.stringify(snapshot.tracks.map((t) => [t.format, t.energy])),
      );
    await new Promise((resolve) => setTimeout(resolve, 500));
  }
  await page.reload();
  await page.evaluate(() => {
    const saved = JSON.parse(localStorage.sideb);
    const id = saved.queue.find((id) => id !== saved.queue[saved.index]);
    localStorage.setItem(
      "sideb.taste",
      JSON.stringify({
        [id]: { heard: true, lastHeard: Date.now() - 9 * 86400000, plays: 1 },
      }),
    );
  });
  await page.reload();
  await page.getByLabel("Режим волны").click();
  await page
    .getByRole("menuitem", { name: "Давно не слушал", exact: true })
    .click();
  await page
    .locator(".wave-why")
    .getByText("Давно не слушали", { exact: true })
    .waitFor();
  await page.getByRole("button", { name: "Настройки волны" }).click();
  await page.getByText("Как подбирается музыка").click();
  await page.getByText("Очистить даты…").click();
  await page.getByText("Удалить даты", { exact: true }).click();
  const cleaned = Object.values((await profile()).taste);
  assert.equal(
    await page.evaluate(() => localStorage.getItem("sideb.taste")),
    null,
  );
  assert.equal(cleaned[0].plays, 1);
  assert(!cleaned[0].lastHeard);
  await page.getByText("Как подбирается музыка").click();
  console.log("rediscovery, explanation and date reset OK");
  await page.getByLabel("Режим волны").click();
  await page.getByRole("menuitem", { name: "Спокойнее", exact: true }).click();
  await page.getByLabel("Пауза", { exact: true }).waitFor();
  await page.locator(".listen").click();
  await page.locator(".listen").click();
  await page.waitForFunction(
    () =>
      getComputedStyle(document.querySelector(".press")).animationPlayState ===
      "running",
  );
  await page.waitForFunction(
    () => document.querySelector(".sticker img")?.naturalWidth > 0,
  );
  const scrub = page.getByLabel("Перемотка", { exact: true });
  async function checkArm(parked = false) {
    await page.waitForFunction((parked) => {
      const svg = document.querySelector(".pickup");
      const pivot = svg.querySelector("circle");
      const tip = svg.querySelector(".lever g rect");
      const disc = document
        .querySelector(".incoming .disc")
        .getBoundingClientRect();
      const radius = disc.width / 2;
      function distance(el, x, y) {
        const p = new DOMPoint(x, y).matrixTransform(el.getScreenCTM());
        return (
          Math.hypot(p.x - disc.x - radius, p.y - disc.y - radius) / radius
        );
      }
      const r = distance(tip, 0, 69);
      return (
        distance(pivot, 53, 380) > 1.104 &&
        (parked ? r > 1 : r > 0.38 && r < 0.98)
      );
    }, parked);
  }
  await checkArm();
  const angle = () =>
    page
      .locator(".incoming .press")
      .evaluate((el) => parseFloat(el.style.rotate));
  await scrub.fill("18");
  assert((await angle()) > 0);
  await page.waitForFunction(() => {
    if (!window.meter) return false;
    const a = new Float32Array(window.meter.fftSize);
    window.meter.getFloatTimeDomainData(a);
    const rms = Math.sqrt(a.reduce((sum, x) => sum + x * x, 0) / a.length);
    return rms > 0.045 && window.media.volume < 0.5;
  });
  const forward = await angle();
  await scrub.fill("5");
  assert((await angle()) < forward);
  await page.getByText("Скретч вкл.").click();
  assert.equal(await page.evaluate(() => window.stylusGain.gain.value), 0);
  assert.equal(await page.evaluate(() => window.media.volume), 1);
  await page.getByText("Скретч выкл.").click();
  const deck = await page.locator(".deck").boundingBox();
  const x = deck.x + deck.width * 0.35,
    y = deck.y + deck.height * 0.5;
  await page.mouse.move(x, y);
  await page.mouse.down();
  await page.mouse.move(x + deck.width * 0.2, y, { steps: 8 });
  await page.mouse.up();
  assert(Number(await scrub.inputValue()) > 11);
  await page.waitForFunction(() => window.media.volume === 1);
  await page
    .locator(".station header")
    .screenshot({ path: "/tmp/sideb-arm.png" });
  console.log("forward, reverse, drag, scratch signal and mute OK");
  await page.getByLabel("Нравится", { exact: true }).click();
  assert.equal(
    await page.locator(".disc").getAttribute("data-kind"),
    "Цветной",
  );
  await page.getByLabel("Винил", { exact: true }).selectOption("По звучанию");
  await page.getByLabel("Режим волны").click();
  await page.getByRole("menuitem", { name: "Встряхнуть", exact: true }).click();
  await page.getByLabel("Пропустить", { exact: true }).click();
  await page.getByLabel("Скрыть из волны").click();
  await page.getByText("Скрытые · 1").click();
  await page.locator(".station .result").first().click();
  await page.reload();
  await page.getByRole("button", { name: "Продолжить", exact: true }).waitFor();
  await page.getByRole("button", { name: "Настройки волны" }).click();
  assert.equal(
    await page.getByLabel("Винил", { exact: true }).inputValue(),
    "По звучанию",
  );
  await page.getByLabel("Винил", { exact: true }).selectOption("Коллекционный");
  await page.getByText("Перемешать всё").click();
  await page.getByLabel("Далее").click();
  await page.getByLabel("Пауза", { exact: true }).click();
  const saved = await page.evaluate(() => JSON.parse(localStorage.sideb));
  assert.equal(new Set(saved.queue).size, 3);
  assert.equal(saved.index, 1);
  await page.getByLabel("Громкость").fill("32");
  await page.getByLabel("Выключить звук").click();
  assert.equal(await page.getByLabel("Громкость").inputValue(), "0");
  await page.getByLabel("Включить звук").click();
  await page.reload();
  await page
    .locator("footer b")
    .getByText(tracks.find((t) => t.id === saved.queue[1]).title)
    .waitFor();
  assert.equal(await page.getByLabel("Громкость").inputValue(), "32");
  for (const width of [1280, 375]) {
    await page.setViewportSize({ width, height: 800 });
    await checkArm(true);
    await page.screenshot({ path: "/tmp/sideb-" + width + ".png" });
    assert(
      await page.evaluate(
        () => document.documentElement.scrollWidth <= innerWidth,
      ),
    );
  }

  console.log("queue, restore, layouts OK");
  const currentQueue = () =>
    page.evaluate(() => JSON.parse(localStorage.sideb).queue);
  await page.locator("footer .radio").click();
  await page.getByText("Слушать · 2").waitFor();
  assert.equal(await page.getByText("Общий исполнитель").count(), 2);
  assert.deepEqual(await currentQueue(), saved.queue);
  await page.keyboard.press("Escape");
  await page.getByRole("dialog").waitFor({ state: "hidden" });
  assert.deepEqual(await currentQueue(), saved.queue);
  await page
    .getByLabel(/Действия с треком/)
    .first()
    .click();
  await page.getByRole("menuitem", { name: "Радио по треку" }).click();
  const expected = await page
    .locator(".radio-pick b")
    .first()
    .waitFor()
    .then(() => page.locator(".radio-pick b").allTextContents());
  await page.getByText("Слушать · 2").click();
  await page.getByLabel("Пауза", { exact: true }).click();
  assert.deepEqual(
    (await currentQueue()).map((id) => tracks.find((t) => t.id === id).title),
    expected,
  );
  console.log("radio preview, cancellation and playback OK");
  await page
    .getByLabel(/Действия с треком/)
    .first()
    .click();
  await page.getByRole("menuitem", { name: "Изменить" }).click();
  await page.getByLabel("Жанр", { exact: true }).fill("Jazz");
  await page.getByLabel("Название", { exact: true }).fill("Manual title");
  await page.getByText("Сохранить", { exact: true }).click();
  await page.locator(".row").getByText("Manual title").waitFor();
  await page
    .locator(".row")
    .filter({ hasText: "Manual title" })
    .getByLabel(/Действия с треком/)
    .click();
  await page.getByRole("menuitem", { name: "Изменить" }).click();
  assert.equal(
    await page.getByLabel("Жанр", { exact: true }).inputValue(),
    "Jazz",
  );
  await page.getByText("История изменений").click();
  await page
    .locator("details .result")
    .getByText("Теги файла", { exact: true })
    .click();
  await page.getByText("Сохранить", { exact: true }).click();
  await page
    .locator(".row")
    .getByText("Manual title")
    .waitFor({ state: "detached" });
  console.log("metadata and restore OK");
  await page.setViewportSize({ width: 1280, height: 800 });
  await page.getByText("Альбомы", { exact: true }).click();
  assert.equal(await page.locator(".grid .card").count(), 1);
  await page.locator(".card-open").click();
  await page.locator('[role="dialog"] .result').first().waitFor();
  assert.equal(await page.locator('[role="dialog"] .result').count(), 3);
  await page.keyboard.press("Escape");
  await page.getByRole("dialog").waitFor({ state: "hidden" });
  await page.getByText("Исполнители", { exact: true }).click();
  await page.locator(".card-open").click();
  await page
    .getByRole("dialog")
    .getByRole("heading", { name: "Альбомы", exact: true })
    .waitFor();
  await page.keyboard.press("Escape");
  await page.getByRole("dialog").waitFor({ state: "hidden" });
  assert.equal(await page.locator(".grid .card").count(), 1);
  await page.getByText("Треки", { exact: true }).click();
  await page.getByPlaceholder("Поиск по библиотеке").fill("Test flac");
  assert.equal(await page.locator(".row .cover").count(), 1);
  console.log("album, artist and filtering OK");
  const fallback = await page.request.get(
    base + "/api/tracks/" + tracks.find((t) => t.format === "flac").id + "/mp3",
  );
  assert.equal(fallback.status(), 200);
  console.log("transcode OK");
  await page.getByPlaceholder("Поиск по библиотеке").fill("");
  await page.getByText("Альбомы", { exact: true }).click();
  const edition = {
    release: "12345678-0000-4000-8000-000000000000",
    album: "Silence II",
    albumArtist: "Test",
    albumArtistIds: "artist-id",
    count: 3,
    date: "2001",
    tracks: tracks.map((t, i) => ({
      title: t.title,
      artist: "Test",
      artistIds: "artist-id",
      recording: "rec" + i,
      disc: "1",
      track: String(i + 1),
      seconds: 25,
    })),
  };
  await page.route("**/api/search/release*", (route) =>
    route.fulfill({ json: [edition] }),
  );
  await page.locator(".card-menu").click();
  await page.getByText("Сопоставить", { exact: true }).click();
  await page.getByLabel("Источник метаданных").selectOption("deezer");
  await page.getByLabel("Источник метаданных").selectOption("itunes");
  await page.getByLabel("Источник метаданных").selectOption("auto");
  await page
    .getByRole("dialog")
    .getByRole("button", { name: "Найти", exact: true })
    .click();
  await page.locator(".result").first().click();
  await page.getByText("Применить · 2").click();
  await page.locator(".card").getByText("Silence II").waitFor();
  const read = async () =>
    (await (await page.request.get(base + "/api/tracks")).json()).tracks;
  const changed = (await read()).filter((t) => t.release === edition.release);
  assert.equal(changed.length, 2);
  assert.equal(changed[0].artistIds, "artist-id");
  const conflict = await page.request.post(base + "/api/metadata", {
    headers: { "x-sideb": "1" },
    data: [changed[0], { ...changed[1], revision: 0 }],
  });
  assert.equal(conflict.status(), 409);
  assert.equal(
    (await read()).find((t) => t.id === changed[0].id).revision,
    changed[0].revision,
  );
  console.log("album match, manual protection and rollback OK");
  await page.getByText("Главная", { exact: true }).click();
  const playRow = (t) =>
    page.locator(".row").getByText(t.title, { exact: true }).click();
  await playRow(changed[0]);
  await page.locator(".outgoing").waitFor({ state: "detached" });
  await playRow(changed[1]);
  assert.equal(await page.locator(".outgoing").count(), 0);
  const other = (await read()).find((t) => t.release !== edition.release);
  await playRow(other);
  await page.locator(".outgoing").waitFor({ state: "attached" });
  await page.locator(".outgoing").waitFor({ state: "detached" });
  await page.emulateMedia({ reducedMotion: "reduce" });
  await playRow(changed[0]);
  assert.equal(await page.locator(".outgoing").count(), 0);
  console.log("album change, same record, reduced motion OK");
  const count = async () => (await profile()).model.count;
  await page.locator(".row .flex").first().click();
  const before = await count();
  await page.getByLabel("Далее", { exact: true }).click();
  assert.equal(await count(), before);
  await page.getByLabel("Режим волны").click();
  await page.getByRole("menuitem", { name: "Для меня", exact: true }).click();
  await page.waitForFunction(
    () =>
      Number(document.querySelector("footer .timeline input").value) > 0 &&
      !!document.querySelector('footer [aria-label="Пауза"]'),
  );
  assert.equal(await count(), before);
  const heart = page.getByLabel("Нравится", { exact: true });
  if ((await heart.getAttribute("aria-pressed")) === "true")
    await heart.click();
  await heart.click();
  assert.equal(await count(), before + 1);
  await page.getByLabel("Пропустить", { exact: true }).click();
  assert.equal(await count(), before + 1);
  await page.reload();
  await page.getByLabel("Играть", { exact: true }).click();
  await page.waitForFunction(
    () =>
      Number(document.querySelector("footer .timeline input").value) > 0 &&
      !!document.querySelector('footer [aria-label="Пауза"]'),
  );
  await page.getByLabel("Пропустить", { exact: true }).click();
  assert.equal(await count(), before + 1);
  await page.getByLabel("Скрыть из волны", { exact: true }).click();
  assert.equal(await count(), before + 2);
  await page.getByRole("button", { name: "Настройки волны" }).click();
  await page.getByText("Как подбирается музыка").click();
  await page.getByText("Начать обучение заново…").click();
  await page.getByText("Сбросить обучение", { exact: true }).click();
  assert.equal(await count(), 0);
  assert.ok(Object.values((await profile()).taste).some((p) => p.hidden));
  const send = async (events) =>
    page.request.post(base + "/api/listener", {
      headers: { "x-sideb": "1" },
      data: events,
    });
  const finish = {
    id: "finish-1",
    kind: "finish",
    track: "test",
    year: 2026,
    at: 12345,
    context: [1, 0, 0, 0, 0, 0, 1],
  };
  const responses = await Promise.all([
    send([finish]),
    send([finish]),
    send([{ ...finish, id: "finish-2" }]),
  ]);
  assert.ok(responses.every((r) => r.status() === 204));
  assert.equal((await profile()).taste.test.plays, 2);
  assert.equal(await count(), 2);
  assert.equal(
    (await send([{ ...finish, id: "invalid", context: [1] }])).status(),
    422,
  );
  await send([
    { id: "clear", kind: "clearDates" },
    { id: "off", kind: "dates", value: false },
    { ...finish, id: "finish-3" },
  ]);
  assert.equal((await profile()).taste.test.lastHeard, undefined);
  const otherDevice = await browser.newPage();
  await otherDevice.goto(base);
  await otherDevice
    .getByPlaceholder("Пароль владельца")
    .fill(process.env.SIDEB_PASSWORD);
  await otherDevice.getByText("Войти").click();
  await otherDevice.getByRole("button", { name: "Настройки волны" }).click();
  await otherDevice.getByText("Как подбирается музыка").click();
  await otherDevice.getByText(/Учтено реакций · 3/).waitFor();
  assert.equal(
    await otherDevice
      .getByLabel("Запоминать дату последнего прослушивания")
      .isChecked(),
    false,
  );
  await otherDevice.route("**/api/listener", (route) => route.abort());
  await otherDevice
    .getByLabel("Запоминать дату последнего прослушивания")
    .click();
  await otherDevice.getByText(/Профиль не синхронизирован/).waitFor();
  assert.equal((await profile()).dates, false);
  await otherDevice.unroute("**/api/listener");
  await otherDevice.reload();
  await otherDevice.getByRole("button", { name: "Настройки волны" }).click();
  await otherDevice.getByText("Как подбирается музыка").click();
  assert.equal(
    await otherDevice
      .getByLabel("Запоминать дату последнего прослушивания")
      .isChecked(),
    true,
  );
  assert.equal((await profile()).dates, true);
  await otherDevice.close();
  console.log(
    "SQLite retry, concurrent updates, date preferences and second browser OK",
  );
  console.log("LinUCB feedback, queue restore and reset OK");
  await page.getByRole("button", { name: "Управление", exact: true }).click();
  await page.locator("aside").getByText("Операции").click();
  await page.getByRole("heading", { name: "Фоновые операции" }).waitFor();
  await page.getByText("Пересчитать цвета").waitFor();
  assert.equal(new URL(page.url()).hash, "#operations");
  await page.reload();
  await page.getByText("Цвет обложек", { exact: true }).first().waitFor();
  console.log("Background operations and direct link OK");
  if (process.env.SIDEB_CHECK_MB) {
    const releases = await page.request.get(
      base + "/api/search/releases?q=Bach",
    );
    assert.equal(releases.status(), 200);
    const id = (await releases.json())[0].release;
    const detail = await page.request.get(base + "/api/search/release?q=" + id);
    assert.equal(detail.status(), 200);
    assert((await detail.json())[0].tracks.length > 0);
    console.log("MusicBrainz release OK");
    const res = await page.request.get(base + "/api/search/musicbrainz?q=Bach");
    assert.equal(res.status(), 200);
    assert((await res.json()).length > 0);
    console.log("MusicBrainz OK");
  }
} finally {
  await browser.close();
}
