import { chromium } from "playwright";
import assert from "node:assert/strict";
const browser = await chromium.launch();
try {
  const page = await browser.newPage();
  page.setDefaultTimeout(8000);
  page.on("pageerror", console.error);
  await page.goto(process.env.SIDEB_TEST_URL);
  await page
    .getByPlaceholder("Пароль владельца")
    .fill(process.env.SIDEB_PASSWORD);
  await page.getByText("Войти").click();
  const click = (text) => page.getByText(text, { exact: true }).click();
  const cards = page.locator(".card b");
  const check = async (expected) => {
    await click("Исполнители");
    await cards.first().waitFor();
    assert.deepEqual((await cards.allTextContents()).sort(), expected.sort());
  };
  const rule = async (action) => {
    await click("Треки");
    await page
      .locator(".row")
      .filter({ hasText: "Test mp3" })
      .getByLabel(/Действия с треком/)
      .click();
    await page.getByRole("menuitem", { name: "Изменить" }).click();
    await page.locator("summary").filter({ hasText: "Исполнители" }).click();
    await click(action);
    await page.getByText("Данные трека").waitFor({ state: "hidden" });
  };
  await page.locator(".row").nth(2).waitFor();
  await check(["Test", "Guest", "Друг"]);
  await page
    .locator(".card")
    .filter({ hasText: "3 трека" })
    .locator(".card-open")
    .click();
  await page.getByRole("heading", { name: "Test", exact: true }).waitFor();
  await page.keyboard.press("Escape");
  await rule("Считать одним исполнителем");
  await check(["Test", "Test;Guest", "Друг"]);
  await page.reload();
  await page.locator(".row, .card").first().waitFor();
  await check(["Test", "Test;Guest", "Друг"]);
  await rule("Вернуть авторазбор");
  await check(["Test", "Guest", "Друг"]);
  console.log("Artist grouping, counts, rules, reload and reset OK");
} finally {
  await browser.close();
}
