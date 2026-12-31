import { chromium } from "playwright";
import assert from "node:assert/strict";
const browser = await chromium.launch();
const base = process.env.SIDEB_TEST_URL;
try {
  const page = await browser.newPage({
    viewport: { width: 1080, height: 940 },
  });
  const errors = [];
  page.on("pageerror", (e) => errors.push(e.message));
  page.setDefaultTimeout(18000);
  await page.goto(base);
  await page
    .getByPlaceholder("Пароль владельца")
    .fill(process.env.SIDEB_PASSWORD);
  const button = (name) =>
    page.getByRole("button", { name, exact: true }).first();
  await button("Войти").click();
  await button("SiftMesh").click();
  await button("Сообщество").click();
  await page.getByText("Мои публикации",{exact:true}).waitFor();
  assert(await button("Отозвать публикации").isDisabled());
  await page.setViewportSize({width:375,height:812});
  assert(await page.locator(".mesh-grid").first().evaluate(el=>el.scrollWidth<=el.clientWidth+1));
  await page.setViewportSize({width:1080,height:940});
  await button("Мой узел").click();
  const panel = page.locator(".volunteer");
  await panel.getByText("Выключено", { exact: true }).waitFor();
  const enable = button("Включить хранение");
  assert(await enable.isDisabled());
  const quota = panel.getByLabel("Место для чужих карточек, МиБ");
  assert.equal(await quota.inputValue(), "16");
  await button("10 ГиБ").click();
  assert.equal(await quota.inputValue(),"10240");
  await panel.getByRole("checkbox").check();
  await enable.click();
  await panel.getByText("В сети", { exact: true }).waitFor();
  await panel.getByText("4", { exact: true }).waitFor();
  await panel.getByText(/из 10 ГиБ/).waitFor();
  await quota.fill("8");
  await button("Применить лимит").click();
  await panel.getByText(/из 8 МиБ/).waitFor();
  await page.setViewportSize({ width: 375, height: 812 });
  await panel.getByText("В сети", { exact: true }).waitFor();
  assert(await panel.evaluate((el) => el.scrollWidth <= el.clientWidth + 1));
  assert.deepEqual(errors, []);
  console.log("Browser consent, status, quota update, mobile layout OK");
} finally {
  await browser.close();
}
