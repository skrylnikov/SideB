import { test } from "node:test";
import assert from "node:assert/strict";
import { suggest } from "./src/matching.ts";
const file = {
  title: "Test!",
  artist: "A",
  track: "2/12",
  disc: "1",
  duration: 20,
};
const entry = {
  ...file,
  title: "test",
  track: "2",
  seconds: 21,
  recording: "id",
};
const match = (changes = {}, tracks = [entry]) =>
  suggest([{ ...file, ...changes }], { release: "edition", tracks })[0];
test("matching tolerates punctuation and track totals", () =>
  assert.equal(match(), 0));
test("manual corrections, conflicting tags and different editions are skipped", () => {
  for (const patch of [
    { artist: "B" },
    { disc: "2" },
    { track: "3" },
    { duration: 26 },
    { source: "manual" },
    { release: "other" },
    { recording: "different" },
  ])
    assert.equal(match(patch), -1);
});
test("recording ID handles translated titles", () =>
  assert.equal(match({ title: "Тест", recording: "id" }), 0));
test("ambiguous matches in both directions are skipped", () => {
  assert.equal(match({}, [entry, entry]), -1);
  assert.deepEqual(suggest([file, file], { tracks: [entry] }), [-1, -1]);
});
test("a catalogue can omit the second artist when the release and position agree", () => {
  const local = {
    ...file,
    album: "1749",
    albumArtist: "zhanulka",
    artist: "zhanulka;КАКАЯ РАЗНИЦА",
    title: "тройка мечей",
    duration: 129.54,
  };
  const track = {
    ...entry,
    artist: "zhanulka",
    title: "тройка мечей",
    seconds: 129,
  };
  const edition = { album: "1749", albumArtist: "zhanulka", tracks: [track] };
  assert.deepEqual(suggest([local], edition), [0]);
  for (const patch of [
    { album: "1748" },
    { artist: "Другой;zhanulka" },
    { duration: 133 },
    { duration: 0 },
    { track: "" },
    { track: "1" },
    { title: "тройка мечей (Remix)" },
    { artistIds: "different" },
    { source: "manual" },
  ]) {
    assert.deepEqual(suggest([{ ...local, ...patch }], edition), [-1]);
  }
  assert.deepEqual(
    suggest([local], { ...edition, tracks: [track, track] }),
    [-1],
  );
});
