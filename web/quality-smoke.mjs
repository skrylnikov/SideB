import { silentAudio, assertSilent } from "./silent-audio.mjs";
import { chromium, webkit, firefox } from "playwright";
import assert from "node:assert/strict";
import { execFileSync } from "node:child_process";
import { join } from "node:path";
import { testLibrary } from "./test-library.mjs";
const { dir, password, boot, prepare, cleanup } = testLibrary();
try {
  prepare();
  for (const ext of ["flac", "opus", "mp3"])
    execFileSync("ffmpeg", [
      "-v",
      "error",
      "-f",
      "lavfi",
      "-i",
      "sine=frequency=880:duration=45",
      "-metadata",
      "title=Fixture " + ext,
      "-metadata",
      "artist=SideB",
      ...(ext === "mp3" ? ["-b:a", "320k"] : []),
      join(dir, "music", "test." + ext),
    ]);
  const base = await boot("/disabled");
  for (const engine of [chromium, webkit, firefox]) {
    const browser = await engine.launch();
    try {
      const page = await browser.newPage();
      await page.addInitScript(silentAudio);
      await page.addInitScript(() => localStorage.setItem("sideb.volume", "0"));
      page.setDefaultTimeout(15000);
      const errors = [];
      let engineRequests = 0;
      page.on("request", (r) => {
        if (new URL(r.url()).pathname.endsWith(".wasm")) engineRequests++;
      });
      page.on("pageerror", (e) => errors.push(e.message));
      page.on("response", (r) => {
        if (r.status() >= 400 && r.url().includes("/quality"))
          console.error(r.url(), r.status());
      });
      await page.goto(base + "/#quality");
      await page.getByPlaceholder("Пароль владельца").fill(password);
      assert.equal(engineRequests, 1, engine.name() + " loads the engine once");
      await page.getByText("Войти").click();
      await page
        .getByRole("heading", { name: "Настройки", exact: true })
        .waitFor();
      const sections = page.getByRole("navigation", {
        name: "Разделы настроек",
      });
      const section = (name) =>
        sections.getByRole("link", { name, exact: true });
      assert.equal(
        await section("Воспроизведение").getAttribute("aria-current"),
        "page",
      );
      await section("Метаданные").click();
      await page.getByLabel("Автоподбор метаданных").waitFor();
      await section("Публикация").click();
      await page.getByRole("heading", { name: "Раздача альбомов" }).waitFor();
      await page.goBack();
      await page.getByLabel("Автоподбор метаданных").waitFor();
      await section("Воспроизведение").click();
      const tracks = (
        await (await page.request.get(base + "/api/tracks")).json()
      ).tracks;
      assert.equal(
        tracks.find((t) => t.format === "opus").title,
        "Fixture opus",
      );
      const id = tracks.find((t) => t.format === "flac").id;
      const mp3 = tracks.find((t) => t.format === "mp3");
      const samples = await page.evaluate(async (id) => {
        const res = await fetch("/api/tracks/" + id + "/gapless");
        if (!res.ok) throw Error(String(res.status));
        const ctx = new OfflineAudioContext(1, 1, 44100);
        const pcm = await ctx.decodeAudioData(await res.arrayBuffer());
        return pcm.length;
      }, mp3.id);
      assert.equal(samples, 45 * 44100);
      console.log(engine.name(), "MP3 via SideB", samples, "frames");
      await page.getByLabel("Без пауз внутри альбома").check();
      await page.getByLabel("Плавный переход в волне").selectOption("4");
      for (const kind of ["opus48", "opus64", "opus160"]) {
        const r = await page.request.get(
          base + "/api/tracks/" + id + "/" + kind,
          { headers: { Range: "bytes=0-31" } },
        );
        assert.equal(r.status(), 206);
        assert.match(r.headers()["content-type"], /ogg|opus/);
        assert.equal((await r.body()).subarray(0, 4).toString(), "OggS");
      }
      assert.equal((await fetch(base + "/api/quality/lab")).status, 401);
      await section("Проверка звука").click();
      await page.getByText("Начать сравнение").click();
      const f = page.frameLocator("iframe");
      await f.locator("#switches button:first-child").waitFor();
      await assertSilent(f);
      for (let i = 0; i < 3; i++) {
        await f.locator("#switches button:first-child").click();
        await f.locator("#switches button:nth-child(2)").click();
        if (i) await f.getByText("Не слышу разницы", { exact: true }).click();
        await f.locator("#answer button.primary").click();
      }
      await f.locator("#apply").click();
      await page.locator("iframe").waitFor({ state: "detached" });
      await section("Хранение").click();
      assert.equal(
        await page.getByLabel("Качество библиотеки").inputValue(),
        "128",
      );
      const strategy = page.getByLabel("Стратегия хранения");
      assert.equal(await strategy.inputValue(), "careful");
      await strategy.selectOption("archive");
      assert.equal(await page.getByLabel("Качество библиотеки").count(), 0);
      await section("Проверка звука").click();
      await page.getByText("Сравнить MP3 и Opus 160").click();
      await f.getByText("MP3 или Opus 160?").waitFor();
      await assertSilent(f);
      assert.match(
        await f.locator("#track option:checked").textContent(),
        /MP3 320/,
      );
      await f.locator("#switches button:first-child").click();
      await f.locator("#switches button:nth-child(2)").click();
      await f.getByText("Одинаково", { exact: true }).click();
      await f.getByText("Включить экономичную стратегию").click();
      await page.locator("iframe").waitFor({ state: "detached" });
      await section("Хранение").click();
      assert.equal(await strategy.inputValue(), "economy");
      assert.equal(
        await page.getByLabel("Качество библиотеки").inputValue(),
        "160",
      );
      await section("Воспроизведение").click();
      await page.getByLabel("Режим", { exact: true }).selectOption("weak");
      await page.reload();
      assert.equal(new URL(page.url()).hash, "#settings/playback");
      await page.setViewportSize({ width: 360, height: 780 });
      await section("Публикация").waitFor();
      assert.ok(
        await sections.evaluate((nav) => nav.scrollWidth <= nav.clientWidth),
      );
      assert.ok(await page.getByLabel("Без пауз внутри альбома").isChecked());
      assert.equal(
        await page.getByLabel("Плавный переход в волне").inputValue(),
        "4",
      );
      assert.equal(
        await page.getByLabel("Режим", { exact: true }).inputValue(),
        "weak",
      );
      await page.getByRole("button", { name: "Меню", exact: true }).click();
      await page.getByRole("button", { name: "Главная", exact: true }).click();
      const path = page.waitForRequest((r) => r.url().includes("/opus48"));
      await page.locator(".row .cover").first().click();
      await path;
      await page.getByRole("button", { name: "Пауза", exact: true }).waitFor();
      await page.waitForFunction(
        () => Number(document.querySelector(".timeline input").value) > 0.1,
      );
      // Seek beyond the ten-second PCM buffer and keep playing via native HTTP.
      await page.getByLabel("Перемотка", { exact: true }).fill("30");
      await page.waitForFunction(
        () => Number(document.querySelector(".timeline input").value) > 30.5,
      );
      await page.getByRole("button", { name: "Меню", exact: true }).click();
      await page
        .getByRole("button", { name: "Настройки", exact: true })
        .click();
      await page
        .getByRole("button", { name: "Сбросить настройки звука" })
        .click();
      await page.getByRole("button", { name: "Отмена" }).click();
      assert.ok(await page.getByLabel("Без пауз внутри альбома").isChecked());
      await page
        .getByRole("button", { name: "Сбросить настройки звука" })
        .click();
      await page.getByRole("button", { name: "Сбросить", exact: true }).click();
      assert.equal(
        await page.getByLabel("Режим", { exact: true }).inputValue(),
        "auto",
      );
      await section("Хранение").click();
      assert.equal(await strategy.inputValue(), "careful");
      assert.deepEqual(errors, []);
      console.log(engine.name(), "quality OK");
    } finally {
      await browser.close();
    }
  }
} finally {
  await cleanup();
}
