import { test } from "node:test";
import assert from "node:assert/strict";
import { recommend } from "./src/radio.ts";
const seed = {
  id: "seed",
  title: "One",
  artist: "A",
  artistIds: "a",
  recording: "rec",
  duration: 100,
  genre: "Jazz; Rock",
  date: "2000",
};
const make = (id, props = {}) => ({
  id,
  title: "Track " + id,
  artist: "B",
  genre: "rock",
  duration: 100,
  ...props,
});
const results = (...tracks) => recommend(seed, tracks).map((p) => p.track.id);
test("skips seed, reissues and near duplicates", () => {
  assert.deepEqual(
    results(
      seed,
      make(1, { recording: "rec" }),
      make(2, { title: "ONE", artist: "a", duration: 102 }),
    ),
    [],
  );
  assert.equal(
    results(make(3, { recording: "other" }), make(4, { recording: "other" }))
      .length,
    1,
  );
});
test("genre and year ranking, shared artist credit, no date-only suggestions", () => {
  const picks = recommend(seed, [
    make(1, { date: "2004-01" }),
    make(2, { artistIds: "a,c", genre: "" }),
    make(3, { date: "2000", genre: "" }),
    make(4, { genre: "", artist: "A", artistIds: "z" }),
  ]);
  assert.deepEqual(
    picks.map((p) => p.track.id),
    [1, 2],
  );
  assert.match(picks[0].reason, /rock · 2004/);
  assert.match(picks[1].reason, /Общий исполнитель/);
});
test("empty tags and compilation placeholders do not link unrelated tracks", () => {
  for (const artist of ["", "Various Artists"])
    assert.deepEqual(recommend({ id: 1, artist }, [{ id: 2, artist }]), []);
});
test("caps tracks per album, artist and station", () => {
  const many = Array.from({ length: 30 }, (_, i) => make(i));
  assert.equal(results(...many).length, 3);
  assert.equal(
    results(...many.map((t) => ({ ...t, releaseGroup: "group" }))).length,
    2,
  );
  assert.equal(
    results(...many.map((t) => ({ ...t, artist: "Artist " + t.id }))).length,
    20,
  );
});
test("alternates performers when possible", () => {
  assert.deepEqual(
    results(make(1, { date: "2000" }), make(2), make(3, { artist: "C" })),
    [1, 3, 2],
  );
});

test("a guest connects solo and collaborative tracks", () => {
  const guest = { key: "name:guest", name: "Guest", role: "featured" };
  const solo = { id: "solo", artist: "Guest", artists: [guest] };
  const joint = {
    id: "joint",
    artist: "A feat. Guest",
    artists: [{ key: "name:a" }, guest],
  };
  assert.equal(recommend(solo, [joint])[0].reason, "Общий исполнитель");
});
