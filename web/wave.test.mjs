import { test } from "node:test";
import assert from "node:assert/strict";
import { choose, edition, albumId, recommendNext } from "./src/wave.ts";
import { planQueue } from "./src/waveQueue.ts";
const a = { id: "a", album: "first", energy: 0 },
  b = { id: "b", album: "second", energy: 1 };
const pick = (mode, profile = {}, recent = [], failed = new Set()) =>
  choose([a, b], mode, profile, recent, failed);
test("discovery hands off from a mesh neighbour to an eligible local track", () => {
  const recent = [a];
  const remote = { id: "mesh", origin: "Mac" };
  const result = planQueue(
    [a, b, { id: "failed" }, { id: "hidden" }],
    {
      mode: "Незнакомое",
      recent,
      profile: { hidden: { hidden: true } },
      failed: new Set(["failed"]),
      options: {},
      neighbours: { seed: a.id, order: [remote.id], remote: [remote] },
    },
    2,
  );
  assert.deepEqual(
    result.map((pick) => pick.track.id),
    ["mesh", b.id],
  );
  assert.deepEqual(recent, [a]);
});
test("energy modes use actual estimates", () => {
  assert.equal(pick("Спокойнее"), a);
  assert.equal(pick("Бодрее"), b);
});
test("hidden, failed and heard recordings stay out of discoveries", () => {
  assert.equal(
    pick("Незнакомое", { a: { heard: true }, b: { liked: true } }),
    undefined,
  );
  assert.equal(pick("Для меня", { a: { hidden: true } }), b);
  assert.equal(pick("Для меня", {}, [b], new Set(["a"])), undefined);
  assert.equal(pick("Незнакомое", {}, [a]), b);
});
test("small libraries can cycle without immediate repeats or alternate copies", () => {
  assert.equal(pick("Бодрее", {}, [a, b]), a);
  assert.equal(
    choose(
      [{ ...b, recording: "rec" }],
      "Для меня",
      {},
      [{ ...a, recording: "rec" }],
      new Set(),
    ),
    undefined,
  );
});
test("collectible pressing milestones and calendar rollover", () => {
  const year = new Date().getFullYear();
  assert.equal(edition(a, {}, false), "Классика");
  assert.equal(edition(a, { a: { liked: true } }, false), "Цветной");
  assert.equal(edition(a, {}, true), "Прозрачный");
  assert.equal(edition(a, { a: { plays: 3 } }, false), "Мрамор");
  assert.equal(edition(a, { a: { liked: true, plays: 5 } }, false), "Брызги");
  const leader = { year, yearly: 10, plays: 10 };
  assert.equal(edition(a, { a: leader }, false), "Золото");
  assert.equal(
    edition(a, { a: leader, b: { year, yearly: 11 } }, false),
    "Мрамор",
  );
  assert.equal(
    edition(a, { a: { ...leader, year: year - 1 } }, false),
    "Мрамор",
  );
});

test("a liked recording helps discover related artists and split genres", () => {
  const liked = { id: "l", artistIds: "one,two", genre: "Jazz; Funk" };
  const match = { id: "m", artistIds: "two", genre: "funk" };
  const unrelated = { id: "u", artistIds: "three", genre: "metal" };
  assert.equal(
    choose(
      [liked, match, unrelated],
      "Незнакомое",
      { l: { liked: true } },
      [],
      new Set(),
    ),
    match,
  );
});
test("album favorites, recent plays and skips affect ranking", () => {
  assert.equal(
    choose([a, b], "Для меня", {}, [], new Set(), false, {
      favorites: new Set([albumId(a)]),
    }),
    a,
  );
  assert.equal(
    pick("Для меня", { a: { lastHeard: Date.now(), liked: true } }),
    b,
  );
  assert.equal(
    choose([a, b], "Для меня", {}, [], new Set(), false, {
      skipped: new Set(["a"]),
    }),
    b,
  );
});
test("rediscovery needs a known date at least a week old", () => {
  const now = Date.now(),
    week = 7 * 86400000;
  const args = [[], new Set(), false, { now }];
  assert.equal(
    choose(
      [a, b],
      "Давно не слушал",
      { a: { lastHeard: now - week }, b: { lastHeard: now - week + 1 } },
      ...args,
    ),
    a,
  );
  assert.equal(
    choose(
      [a, b],
      "Давно не слушал",
      { a: { heard: true }, b: { hidden: true, lastHeard: now - week } },
      ...args,
    ),
    undefined,
  );
});
test("one common genre and compilation credits give no personal signal", () => {
  const tracks = [a, b].map((t) => ({
    ...t,
    genre: "Pop",
    artist: "Various Artists",
  }));
  const result = recommendNext(
    tracks,
    "Незнакомое",
    { a: { liked: true } },
    [],
    new Set(),
  );
  assert.equal(result.track.id, "b");
  assert.doesNotMatch(result.reason, /жанр|исполнитель/i);
});
test("discovery remembers skipped tracks beyond the displayed queue", () => {
  assert.equal(
    choose([a, b], "Незнакомое", {}, [], new Set(), false, {
      discovered: new Set(["a", "b"]),
    }),
    undefined,
  );
});
test("merged CLAP order feeds the same bandit and remote skips and dislikes apply", () => {
  const seed = { ...a, id: "seed", album: "seed" };
  const local = { ...b, energy: null };
  const peer = { ...local, id: "external", album: "third", origin: "Synology" };
  const pick = (profile = {}, failed = new Set()) =>
    recommendNext([local, peer], "Для меня", profile, [seed], failed, false, {
      meshOrder: [peer.id, ...Array(20).fill("unavailable"), local.id],
    });
  assert.equal(pick().track, peer);
  assert.equal(pick().context[0], 1);
  assert.match(pick().reason, /Synology/);
  assert.equal(pick({ external: { hidden: true } }).track, local);
  assert.equal(pick({}, new Set([peer.id])).track, local);
});

import { situation, localModel } from "./src/wave.ts";
test("discovery balance respects constraints and falls back on a small library", () => {
  const profile = { a: { heard: true } };
  const chooseWith = (options) =>
    choose([a, b], "Для меня", profile, [], new Set(), false, options);
  assert.equal(chooseWith({ discovery: 0 }), a);
  assert.equal(chooseWith({ discovery: 100 }), b);
  assert.equal(chooseWith({ discovery: 100, excluded: new Set(["b"]) }), a);
  profile.b = { snoozedUntil: 10 };
  assert.equal(chooseWith({ discovery: 100, now: 9 }), a);
  assert.equal(chooseWith({ discovery: 100, now: 10 }), b);
  assert.equal(
    choose([a, b], "Незнакомое", profile, [], new Set(), false, {
      discovery: 0,
    }),
    b,
  );
});
test("session energy, sound anchor and artist controls steer the next pick", () => {
  const x = { ...a, artist: "Alpha" },
    y = { ...b, artist: "Beta" };
  const pick = (options) =>
    choose([x, y], "Для меня", {}, [], new Set(), false, options);
  assert.equal(pick({ mood: 0 }), x);
  assert.equal(pick({ mood: 1 }), y);
  assert.equal(pick({ less: { alpha: "Alpha" } }), y);
  assert.equal(
    pick({
      anchor: { id: "z" },
      sound: { ids: ["z", "a", "b"], rankings: { DSP: [[1], [], []] } },
    }),
    x,
  );
});
test("time context respects privacy and falls back to general model before eight signals", () => {
  assert.equal(situation("clock", false, 9), undefined);
  assert.equal(situation("work", false, 9), "work");
  assert.deepEqual(
    [2, 6, 12, 18].map((h) => situation("clock", true, h)),
    ["night", "morning", "day", "evening"],
  );
  const general = { count: 42 },
    context = { count: 7 };
  assert.equal(localModel(general, context), general);
  context.count++;
  assert.equal(localModel(general, context), context);
});

test("edition identifiers do not replace favorite album keys", () => {
  const song = { ...a, artist: "Group", albumKey: '["first","Group"]' };
  const pick = recommendNext([song], "Для меня", {}, [], new Set(), false, {
    favorites: new Set([albumId(song)]),
  });
  assert.equal(pick.context[2], 1);
});
