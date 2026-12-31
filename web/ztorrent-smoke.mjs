import assert from "node:assert/strict";
import { chromium } from "playwright";
import { testLibrary } from "./test-library.mjs";

const { prepare, boot, stop, cleanup, password } = testLibrary();
const browser = await chromium.launch();
try {
  prepare();
  for (const restarted of [false, true]) {
    const base = await boot("/disabled", "desktop");
    const page = await browser.newPage({
      viewport: { width: 375, height: 812 },
    });
    page.setDefaultTimeout(10000);
    await page.goto(base + "/#settings/ztorrent");
    await page.getByPlaceholder("Пароль владельца").fill(password);
    await page.getByText("Войти").click();
    const pending = page.getByText(/Перезапустите сервер SideB/);
    async function toggle(label, path, initial = false) {
      const box = page.getByLabel(label);
      assert.equal(await box.isChecked(), restarted ? !initial : initial);
      if (restarted) return;
      const saved = page.waitForResponse(
        (r) => r.url().endsWith(path) && r.request().method() === "POST",
      );
      await box.click();
      assert.ok((await saved).ok());
      await page.waitForFunction(
        ([input, before]) => input.checked !== before,
        [await box.elementHandle(), initial],
      );
    }
    await toggle("Быстрый старт µTP", "/settings/utp", true);
    await toggle("Гибридная отдача µTP", "/settings/utp");
    assert.equal(await pending.isVisible(), !restarted);
    await page
      .getByRole("navigation", { name: "Разделы настроек" })
      .getByRole("link", { name: "Публикация" })
      .click();
    await toggle("Части по 32 КиБ", "/albums/settings", true);
    await toggle(
      "Автоматически публиковать альбомы и фото исполнителей",
      "/albums/settings",
    );
    await page.close();
    await stop();
  }
  console.log("Z-Torrent settings persist across server restart");
} finally {
  await browser.close();
  await cleanup();
}
