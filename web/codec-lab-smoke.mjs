import { silentAudio, assertSilent } from "./silent-audio.mjs";
import assert from "node:assert/strict";
import { readFile } from "node:fs/promises";
import { resolve } from "node:path";
import { pathToFileURL } from "node:url";
import { chromium, webkit, firefox } from "playwright";
const url = pathToFileURL(
  resolve(process.argv[2] || "data/codec-lab-30", "index.html"),
).href;
for (const browserType of [chromium, webkit, firefox]) {
  const browser = await browserType.launch();
  try {
    const page = await browser.newPage();
    await page.addInitScript(silentAudio);
    const errors = [];
    page.on("pageerror", (e) => errors.push(e.message));
    page.setDefaultTimeout(7500);
    await page.goto(url);
    await assertSilent(page);
    await page.waitForSelector("#play:enabled");
    if (browserType === chromium && process.env.SIDEB_LAB_PREVIEW) {
      await page.setViewportSize({ width: 950, height: 900 });
      await page.screenshot({ path: process.env.SIDEB_LAB_PREVIEW });
    }
    const hearBoth = async () => {
      await page.click("#switches button:first-child");
      await page.click("#switches button:nth-child(2)");
    };
    const next = async () => page.click("#answer button.primary");
    const tie = async () => {
      await hearBoth();
      await page.click("#answer button:nth-child(3)");
      await next();
    };
    assert.equal(
      await page.textContent("#switches button:first-child"),
      "Оригинал",
    );
    assert(await page.isDisabled("#answer button"));
    await hearBoth();
    await next();
    await tie();
    await tie();
    assert.match(await page.textContent("#cards"), /Opus 64.*Opus 128/);
    const before = await page.textContent("#total");
    await page.check("#keep");
    assert.notEqual(await page.textContent("#total"), before);
    await page.click("#back");
    await tie();
    await page.click("#another");
    assert.equal(await page.inputValue("#track"), "1");
    for (const k of [64, 80, 96, 128, 160]) {
      await hearBoth();
      assert.match(
        await page.textContent("#hint"),
        new RegExp("Opus " + k + " "),
      );
      const original = await page.evaluate(() => mapping.indexOf(1));
      await page.locator("#answer button").nth(original).click();
      await next();
    }
    assert.match(await page.textContent("#cards"), /FLAC.*FLAC/);
    assert.equal(await page.isVisible("#keepLabel"), false);
    await page.click("#repeat");
    await hearBoth();
    await next();
    for (const k of [48, 32]) {
      await hearBoth();
      await page.click("#answer button:nth-child(3)");
      await page.getByText("Проверить Opus " + k, { exact: true }).click();
    }
    await tie();
    await tie();
    assert.match(await page.textContent("#cards"), /Opus 32.*Opus 128/);
    await page.click("#toggle");
    await page.selectOption("#track", "0");
    console.log(browserType.name(), await page.textContent("#storage"));
    await page.selectOption("#archive", "1");
    assert.match(await page.textContent("#storage"), /FLAC/);
    assert.equal(await page.getAttribute("#seek", "max"), "30");
    for (const k of [24, 32, 48, 80, 96, 64]) {
      await page.selectOption("#stream", "Opus" + k);
      await page.waitForSelector("#play:enabled");
    }
    await page.click("#play");
    await page.waitForFunction(
      () => +document.querySelector("#seek").value > 0.1,
    );
    await page.click("#switches button:nth-child(2)");
    await page.click("#switches button:nth-child(3)");
    await page.click("#play");
    await page.locator("#seek").evaluate((el) => {
      el.value = 29;
      el.dispatchEvent(new Event("input"));
    });
    await page.click("#play");
    await page.waitForFunction(
      () => +document.querySelector("#seek").value > 29.1,
    );
    await page.waitForFunction(
      () => +document.querySelector("#seek").value < 1,
    );
    await page.click("#answer button:first-child");
    for (let i = 1; i < 12; i++) {
      for (const n of [1, 2, 3])
        await page.click("#switches button:nth-child(" + n + ")");
      await page.click("#answer button:first-child");
    }
    assert.match(await page.textContent("#history"), /\/12/);
    await page.selectOption("#mode", "prefer");
    await page.selectOption("#pair", "lo");
    await page.selectOption("#track", "1");
    await page.selectOption("#library", "AAC192");
    await page.click("#switches button:first-child");
    await page.click("#switches button:nth-child(2)");
    await page.click("#answer button:last-child");
    const download = page.waitForEvent("download");
    await page.click("#save");
    const data = JSON.parse(
      await readFile(await (await download).path(), "utf8"),
    );
    assert.equal(data.historyRows[0].mode, "prefer");
    assert.deepEqual(data.historyRows[1].recommendation.variants, [
      "Opus64",
      "Opus128",
      "FLAC",
    ]);
    assert.equal(data.historyRows.at(-2).answers.length, 12);
    assert.deepEqual(data.historyRows.at(-1).pair, ["AAC192", "FLAC"]);
    assert.equal(data.historyRows.at(-1).answers[0].choice, "=");
    await page.setViewportSize({ width: 375, height: 820 });
    assert(
      await page.evaluate(
        () => document.documentElement.scrollWidth <= innerWidth,
      ),
    );
    assert.deepEqual(errors, []);
    console.log("OK");
  } finally {
    await browser.close();
  }
}
