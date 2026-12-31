import { chromium } from "playwright";
import assert from "node:assert/strict";
const base = process.env.SIDEB_TEST_URL || "http://127.0.0.1:3080";
const browser = await chromium.launch({ args: ["--mute-audio"] });
try {
  const page = await browser.newPage();
  page.setDefaultTimeout(7500);
  page.on("pageerror", console.error);
  assert.equal((await page.request.get(base + "/api/lab")).status(), 401);
  await page.goto(base + "/#lab");
  await page
    .getByPlaceholder("Пароль владельца")
    .fill(process.env.SIDEB_PASSWORD);
  await page.getByText("Войти").click();
  const rows = page.locator("article .audition");
  await rows.first().waitFor();
  assert.equal(await rows.count(), 10);
  const vote = page.getByText("За А", { exact: true });
  assert.ok(await vote.isDisabled());
  for (const n of [0, 5]) {
    await rows.nth(n).click();
    await page.waitForFunction(() => {
      const a = document.querySelector(".lab audio");
      return a && !a.paused && a.readyState >= 2 && a.currentTime > 1;
    });
    await rows.nth(n).and(page.locator(".active")).waitFor();
    if (n === 0) {
      await page.evaluate(() => {
        const a = document.querySelector(".lab audio");
        a.currentTime = a.duration / 2 + 10.1;
      });
      await rows.nth(1).and(page.locator(".active")).waitFor();
    }
  }
  await vote.click();
  await page.getByText("Скачать оценки").waitFor();
  await page.getByText("Следующий раунд").click();
  assert.ok(await vote.isDisabled());
  assert.equal(
    await page.evaluate(
      () => JSON.parse(localStorage.getItem("sideb.lab.v1")).length,
    ),
    1,
  );
  assert.equal(
    await page.evaluate(() => localStorage.getItem("sideb.taste")),
    null,
  );
  for (const width of [1280, 375]) {
    await page.setViewportSize({ width, height: 820 });
    assert.ok(
      await page.evaluate(
        () => document.documentElement.scrollWidth <= innerWidth,
      ),
    );
  }
  const lab = await (await page.request.get(base + "/api/lab")).json();
  const methods = [
    "Моя волна",
    "Общая модель",
    "С настройками",
    ...Object.keys(lab.rankings),
  ];
  for (const [i, method] of methods.entries()) {
    for (const other of methods.slice(i + 1)) {
      await page
        .getByRole("textbox", { name: "Сравнить", exact: true })
        .click();
      await page
        .getByRole("option", { name: method + " × " + other, exact: true })
        .click();
      assert.equal(await rows.count(), 10);
      assert.ok(await vote.isDisabled());
      console.log(method, other, "OK");
    }
  }
  console.log("Lab OK");
} finally {
  await browser.close();
}
