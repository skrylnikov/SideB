import { chromium } from "playwright";
import assert from "node:assert/strict";
import { execFileSync } from "node:child_process";
import { writeFileSync } from "node:fs";
import { join } from "node:path";
import { testLibrary } from "./test-library.mjs";

const { dir, password, prepare, boot, cleanup } = testLibrary();
let browser;
try {
  prepare();
  const db = join(dir, "artists.db"),
    cli = join(dir, "guest.mjs");
  execFileSync("sqlite3", [
    db,
    `CREATE TABLE tracks(name,artist,artist_id,album,album_id,year,title,track_id,isrc,seconds,genres,tempo,energy);
 INSERT INTO tracks VALUES
 ('орбита','Орбита','a','Лёд','x',2023,'Луч','1','',5,'Pop',118,0.5),
 ('орбита','Орбита','a','Лёд','x',2023,'Мир','2','',6,'Pop',119,0.6),
 ('орбита','Орбита','a','Лёд','x',2023,'Свет','3','',7,'Pop',120,0.7),
 ('маяк','Маяк','b','Сон','y',2020,'Ветер','4','',8,'Rock',90,0.8);`,
  ]);
  execFileSync("ffmpeg", [
    "-v",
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
    "album=Лёд",
    "-metadata",
    "title=Луч",
    join(dir, "music", "test.flac"),
  ]);
  writeFileSync(
    cli,
    `#!/usr/bin/env node
 import {readFileSync} from "node:fs";
 readFileSync(0);
 if(process.argv[2]==="duplicates"){console.log("[]");process.exit(0)}
 const hit={author:"guest",id:"demo",revision:Date.now(),card:{artist:"Орбита",album:"Лёд",title:"Мир",year:2023},appearance:{torrent:{variants:[{hash:"a".repeat(64),index:3,format:"flac",rate:0,original:true,bytes:30000}]}}};
 console.log(JSON.stringify({hits:process.argv[2]==="community-search-sources"?[hit,{...hit,id:"stale",stale:true,card:{...hit.card,title:"Свет"}}]:[],partial:true}));
 `,
    { mode: 0o700 },
  );
  const url = await boot(cli, undefined, db);
  browser = await chromium.launch();
  const page = await browser.newPage({ viewport: { width: 390, height: 844 } });
  page.setDefaultTimeout(10000);
  const get = async (path) =>
    (await page.request.get(url + "/api/" + path)).json();
  async function post(path, data) {
    const r = await page.request.post(url + "/api/" + path, {
      headers: { "x-sideb": "1", "content-type": "application/json" },
      data: JSON.stringify(data),
    });
    assert(r.ok(), await r.text());
    return r;
  }
  await post("login", password);
  const community = "siftmesh/community";
  await post(community, {
    revision: (await get(community)).revision,
    receive: true,
  });
  const calls = [];
  page.on("request", (r) => {
    if (r.url().includes("/api/siftmesh/") && r.url().endsWith("search"))
      calls.push(new URL(r.url()).pathname);
  });
  await post("enrichment", { enabled: true });
  await page.goto(url);
  await page.getByRole("button",{name:"Меню",exact:true}).click();
  await page.getByText("Исполнители", { exact: true }).click();
  await page.locator(".card-open").click();
  const catalog = page.locator(".artist-catalog");
  await catalog.locator("summary").first().click();
  await catalog.getByText("Доступен в сети", { exact: true }).waitFor();
  assert.equal(await catalog.locator(".catalog-song").count(), 3);
  assert.deepEqual(calls, ["/api/siftmesh/community/search"]);
  const status = catalog.getByRole("status");
  assert.match(await status.innerText(), /Выдача SiftMesh/);
  assert(
    await status.evaluate(
      (el) =>
        el.scrollWidth <= el.clientWidth + 1 &&
        el.scrollHeight <= el.clientHeight + 1,
    ),
  );
  await catalog.getByText("Скачан", { exact: true }).waitFor();
  await catalog.getByText("Нет трека", { exact: true }).waitFor();
  await page.keyboard.press("Escape");
  await page.getByPlaceholder("Поиск по библиотеке").fill("Маяк");
  await page.getByText("Открыть дискографию «Маяк»").click();
  await catalog.locator("summary").first().click();
  await catalog.getByText("Ветер", { exact: true }).waitFor();
  let track;
  for (let i = 0; i < 24; i++) {
    track = (await get("tracks")).tracks[0];
    if (track?.embeat) break;
    await new Promise((resolve) => setTimeout(resolve, 500));
  }
  assert.equal(track.genre, "Pop");
  assert.equal(track.date, "2023");
  const path = "tracks/" + track.id;
  const history = await get(path);
  assert.equal(history[0].provenance.genre.source, "embeat");
  assert(!history.at(-1).fields.genre);
  await post(path, { ...track, genre: "Jazz", manualFields: ["genre"] });
  assert.equal((await get("tracks")).tracks[0].genre, "Jazz");
  assert.equal((await get(path))[0].provenance.genre.locked, true);
  console.log(
    "OK local, signed-offer shape, stale, absent artist, enrichment, history and manual override",
  );
} finally {
  await browser?.close();
  await cleanup();
}
