import { chromium } from "playwright";
import assert from "node:assert/strict";
import { execFileSync } from "node:child_process";
import { readFileSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import { testLibrary } from "./test-library.mjs";
const { dir, password, prepare, boot, cleanup } = testLibrary();
let browser;
try {
  prepare();
  execFileSync("ffmpeg", [
    "-loglevel",
    "error",
    "-f",
    "lavfi",
    "-i",
    "anullsrc",
    "-t",
    "5",
    "-metadata",
    "artist=Орбита",
    "-metadata",
    "album=Океан",
    "-metadata",
    "title=Остров",
    "-metadata",
    "date=2023",
    join(dir, "music", "test.flac"),
  ]);
  // Use the real SideB endpoints and a disposable guest process. Nothing
  // from this fixture should ever reach the public network.
  const cli = join(dir, "test-guest.mjs");
  const log = join(dir, "requests.log");
  writeFileSync(log, "");
  writeFileSync(
    cli,
    `#!/usr/bin/env node
    import {readFileSync,appendFileSync} from "node:fs";
    const cmd=process.argv[2];
    if(cmd==="duplicates"){readFileSync(0);console.log("[]");process.exit(0);}
    if(cmd!=="community-search-sources")process.exit(1);
    const input=JSON.parse(readFileSync(0,"utf8"));
    appendFileSync(${JSON.stringify(log)}, JSON.stringify([cmd,input])+"\\n");
    const artist="Орбита", text=input.text;
    const one={artist:"Орбита feat. Полюс",album:"Невесомость",title:"До рассвета",year:2025};
      const cards=text===artist?[one,{artist,album:"Полночь",title:"Снизу вверх",year:2020},{artist,title:"Остров",album:"Океан",year:2023},
         {artist,title:"Маяк",album:"Океан",year:2018},{artist:"Другая группа",title:artist,album:"Не попадает",year:2021}]
        : text==="Полюс"?[{artist:text,album:"Широта",title:"Карта",year:2019}]
        : text==="Орбита Невесомость"?[one,{...one,title:"Космос",artist}]:[];
      const hits=cards.map((card,i)=>({author:"guest",id:String(i),revision:1,card,stale:card.album==="Полночь"}));
      console.log(JSON.stringify({hits,partial:true}));
  `,
    { mode: 0o700 },
  );
  const requests = () =>
    readFileSync(log, "utf8")
      .trim()
      .split("\n")
      .filter(Boolean)
      .map((s) => JSON.parse(s));
  const url = await boot(cli);
  browser = await chromium.launch();
  const page = await browser.newPage({
    viewport: { width: 1200, height: 1100 },
  });
  const errors = [];
  page.on("pageerror", (e) => errors.push(e.message));
  page.setDefaultTimeout(7500);
  await page.goto(url);
  await page.getByPlaceholder("Пароль владельца").fill(password);
  await page.getByRole("button", { name: "Войти", exact: true }).click();
  await page.locator(".row .cover").first().waitFor();
  await page.getByText("Исполнители", { exact: true }).click();
  await page.locator(".card-open").click();
  const dialog = page.getByRole("dialog");
  const button = (name) => dialog.getByRole("button", { name, exact: true });
  const back = () => button("Назад").click();
  const items = dialog.locator(".discovery-item");
  await button("Искать в SiftMesh").waitFor();
  assert.deepEqual(requests(), []);
  await button("Искать в SiftMesh").click();
  await dialog.getByText(/Включите поиск в сообществе/).waitFor();
  assert.deepEqual(requests(), []);
  const api = url + "/api/siftmesh/community";
  const cfg = await (await page.request.get(api)).json();
  assert.equal(cfg.receive, false);
  const enabled = await page.request.post(api, {
    headers: { "x-sideb": "1" },
    data: { revision: cfg.revision, receive: true },
  });
  assert.equal(enabled.ok(), true);
  await button("Обновить").click();
  await dialog.getByText(/резервные данные/).waitFor();
  assert.equal(await items.count(), 4);
  assert.equal(
    await dialog.getByText("Не попадает", { exact: true }).count(),
    0,
  );
  assert.deepEqual(requests(), [
    ["community-search-sources", { text: "Орбита" }],
  ]);
  await items.first().locator("summary").click();
  assert.equal(await items.first().locator(".discovery-song").count(), 1);
  await items.first().getByText("Участники", { exact: true }).waitFor();
  if (process.env.SIDEB_DISCOVERY_SCREENSHOT)
    await dialog.screenshot({
      path: process.env.SIDEB_DISCOVERY_SCREENSHOT,
      animations: "disabled",
    });
  await dialog.getByRole("checkbox").check();
  assert.equal(await items.count(), 3);
  await items.first().getByText("Искать треки альбома").click();
  await dialog.getByText("Космос", { exact: true }).waitFor();
  assert.equal(requests().at(-1)[1].text, "Орбита Невесомость");
  await back();
  await button("Полюс").click();
  await dialog.getByText("Широта", { exact: true }).waitFor();
  assert.equal(requests().at(-1)[1].text, "Полюс");
  await back();
  const owned = items.filter({
    has: page.locator(".discovery-state.local"),
  });
  await owned.locator("summary").click();
  await owned.getByText("Открыть в коллекции").click();
  await dialog.getByRole("heading", { name: "Океан", exact: true }).waitFor();
  await back();
  await page.setViewportSize({ width: 390, height: 844 });
  await items.first().locator("summary").click();
  assert.ok(
    await dialog.evaluate((el) => el.scrollWidth <= el.clientWidth + 1),
  );
  assert.equal(requests().length, 3);
  await back();
  await button("Искать в SiftMesh").waitFor();
  assert.deepEqual(errors, []);
  console.log(
    "OK local server, guest inputs, community opt-in, warnings, merge, album, artist, back, mobile",
  );
} finally {
  await browser?.close();
  await cleanup();
}
