import assert from "node:assert/strict";
import test from "node:test";
import {
  compareMesh,
  searchable,
  searchMesh,
  readMeshStream,
} from "./src/discoverReleases.ts";

const artist = "Орбита";
const local = {
  artist,
  album: "Лёд",
  date: "2020-03",
  title: "Луч",
  release: "first",
};
const card = { artist, album: "лед", year: 2020, title: "Луч" };
const pub = (c, stale = false) => ({ card: c, stale });
const compare = (entries, all = [local], q = { artist }) =>
  compareMesh(q, { entries, received: 1, warnings: [] }, all);

test("Merges duplicate sources, keeps reissues and unmatched tracks separate", () => {
  const data = compare([
    pub(card),
    pub({ ...card, album: "Лёд" }, true),
    pub({ ...card, year: 2022 }),
    pub({ ...card, title: "Снег" }),
    pub({ ...card, album: "", title: "Концерт" }),
    pub({ ...card, album: "", title: "Репетиция" }),
    pub({ ...card, artist: "Другая Орбита", title: artist }),
  ]);
  assert.equal(data.releases.length, 4);
  const album = data.releases.find((r) => r.status === "local");
  assert.equal(album.local, local);
  assert.deepEqual(
    album.rows.map((row) => row.matched),
    [true, false],
  );
  assert.equal(album.rows[0].stale, false);
  assert.equal(data.releases.find((r) => r.year === 2022).status, "missing");
});

test("Missing years, ambiguous editions and namesakes never auto-link", () => {
  const person = (id) => ({
    ...local,
    artists: [{ name: artist, key: "id:" + id }],
  });
  for (const [remote, all] of [
    [{ ...card, year: undefined }, [local]],
    [card, [{ ...local, date: "" }]],
    [card, [local, { ...local, release: "other" }]],
    [card, [person(1), person(2)]],
    [{ ...card, album: "Тёзка" }, [person(1), person(2)]],
  ]) {
    const [r] = compare([pub(remote)], all).releases;
    assert.equal(r.status, "uncertain");
    assert.equal(r.local, undefined);
  }
});

test("Discovers guests and hosts only for the selected edition and artist", () => {
  const data = compare(
    [
      pub({ ...card, artist: "Орбита (feat. Маяк)" }),
      pub({ ...card, artist: "Мост ft. Орбита" }),
      pub({ ...card, artist: "Орбита, Маяк" }),
      pub({ ...card, artist: "Орбита feat. Искра", year: 1999 }),
      pub({ ...card, artist: "Орбита feat. Море", album: "Сборник" }),
      pub({ ...card, artist: "Орбита & друзья" }),
      pub({ ...card, artist: "Орбита feat. Лада" }),
    ],
    [local, { ...local, artist: "Лада" }],
    { artist, album: "Лёд", year: 2020 },
  );
  assert.deepEqual(data.discoveries, ["Маяк", "Мост"]);
  assert.equal(data.releases[0].rows.length, 4);
});

test("Network failure reports the error without querying another source", async () => {
  const result = await searchMesh(
    async () => {
      throw Error("offline");
    },
    { artist },
    new AbortController().signal,
    { receive: true },
  );
  assert.equal(result.received, 0);
  assert.deepEqual(result.warnings, ["offline"]);
});

test("Text limits, opt-out and abort prevent follow-up guest requests", async () => {
  for (const bad of ["🎵а", "я".repeat(97), "a ".repeat(13), "a\nb"])
    assert.equal(searchable(bad), false);
  const calls = [];
  const ctrl = new AbortController();
  const api = async (path, body) => {
    calls.push([path, body]);
    if (path === "siftmesh/community") return { receive: false };
    return { hits: [] };
  };
  await searchMesh(api, { artist: "Я" }, ctrl.signal);
  assert.equal(calls.length, 0);
  await searchMesh(api, { artist }, ctrl.signal);
  assert.deepEqual(calls, [["siftmesh/community", undefined]]);
  await assert.rejects(
    searchMesh(
      async (...args) => {
        ctrl.abort();
        return api(...args);
      },
      { artist },
      ctrl.signal,
    ),
    { name: "AbortError" },
  );
  assert.equal(calls.length, 2);
});

test("Direct holders supply public cards and offers in one request", async () => {
  for (const receive of [true, false]) {
    const calls = [];
    const result = await searchMesh(
      async (path) => {
        calls.push(path);
        if (path === "siftmesh/community") return { receive };
        return { hits: [{ card, playable: { id: "live" } }], partial: true };
      },
      { artist },
      new AbortController().signal,
    );
    assert.deepEqual(
      calls,
      receive
        ? ["siftmesh/community", "siftmesh/community/search"]
        : ["siftmesh/community"],
    );
    assert.equal(result.entries[0]?.playable?.id, receive ? "live" : undefined);
    assert.equal(result.warnings.length, 1);
  }
});

test("Mesh streams handle split UTF-8, early metadata and interrupted checks", async () => {
  const first = { preview: "live", hits: [{ card }] };
  const last = { partial: true, hits: [] };
  const stream = (frames) =>
    new ReadableStream({
      start(c) {
        for (const byte of new TextEncoder().encode(
          frames.map((f) => JSON.stringify(f) + "\n").join(""),
        ))
          c.enqueue(Uint8Array.of(byte));
        c.close();
      },
    });
  const seen = [];
  assert.deepEqual(
    await readMeshStream(stream([first, last]), (p) => seen.push(p)),
    last,
  );
  assert.deepEqual(seen, [first]);
  await assert.rejects(
    readMeshStream(stream([first]), () => {}),
    /прерван/,
  );
  await assert.rejects(
    readMeshStream(stream([{ error: "failed" }]), () => {}),
    /failed/,
  );
});
