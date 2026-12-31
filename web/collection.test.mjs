import { test } from "node:test";
import assert from "node:assert/strict";
import {
  entry,
  matches,
  lookup,
  summarize,
  unfinishedAlbums,
  orderTracks,
  indexTracks,
} from "./src/collection.ts";
const song = {
  id: "one",
  recording: "mbid",
  artist: "Ada",
  title: "A",
  genre: "Trip-Hop",
  energy: 0.4,
  date: "2012-01",
  album: "Demo",
};
test("local search keeps phrases and ё, global search matches words across credits", () => {
  const track = {
    ...song,
    title: "Зелёный свет",
    artists: [{ name: "Guest" }],
    participants: [{ name: "Producer" }],
  };
  const search = indexTracks([song, track]);
  assert.deepEqual(search("зелёный свет", false), [track]);
  assert.deepEqual(search("зеленый", false), []);
  assert.deepEqual(search("свет зелёный", false), []);
  assert.deepEqual(search("producer  зеленый guest", true), [track]);
  assert.deepEqual(search("demo", false), [song, track]);
});
const rules = {
  genre: "trip",
  from: 2012,
  to: 2013,
  low: 40,
  high: 70,
  plays: 3,
  days: 7,
  liked: true,
};
const taste = { mbid: { liked: true, plays: 3, lastHeard: 1000 } };
test("smart lists require known dates and energy when filtered and include boundaries", () => {
  const now = 1000 + 7 * 86400000;
  assert.ok(matches(song, rules, taste, now));
  for (const patch of [
    { date: null },
    { energy: null },
    { energy: 0.8 },
    { date: "2020" },
    { genre: "Jazz" },
  ])
    assert.ok(!matches({ ...song, ...patch }, rules, taste, now));
  assert.ok(!matches(song, rules, taste, now - 1));
  assert.ok(!matches(song, rules, { mbid: { liked: true, plays: 3 } }, now));
  assert.ok(
    matches(
      { ...song, energy: null, date: null },
      { genre: "", liked: false },
      {},
      now,
    ),
  );
});
test("playlist resolution prefers exact files, then another copy of the recording", () => {
  const copy = { ...song, id: "copy" };
  assert.equal(lookup([copy, song])(entry(song)), song);
  assert.equal(lookup([copy])(entry(song)), copy);
  assert.equal(lookup([])(entry(song)), undefined);
});
test("calendar totals exclude heard events, recognize returning artists and unknown sources", () => {
  const finish = {
    kind: "finish",
    at: 100,
    track: "mbid",
    seconds: 61,
    item: null,
  };
  const rows = [
    finish,
    { ...finish, at: 1 },
    { ...finish, kind: "heard" },
    { ...finish, at: 200 },
    {
      ...finish,
      at: 120,
      item: { ...entry(song), artist: "Bea", origin: "Mac" },
    },
  ];
  const stats = summarize(rows, 100, lookup([song]), 200);
  assert.equal(stats.seconds, 122);
  assert.equal(stats.count, 2);
  assert.equal(stats.remote, 1);
  assert.equal(stats.known, 1);
  assert.deepEqual(stats.discoveries, ["Bea"]);
  assert.equal(
    stats.months.reduce((x, y) => x + y),
    2,
  );
});
test("history and playlists follow a hidden copy without a recording ID", () => {
  const visible = { ...song, recording: "", aliases: ["hidden"] };
  const find = lookup([visible]);
  assert.equal(find({ ...song, recording: "", id: "hidden" }), visible);
  assert.equal(find(null, "hidden"), visible);
});

test("continue albums skips unheard and finished releases and orders remaining tracks by disc", () => {
  const songs = [
    song,
    { ...song, recording: "", id: "last", disc: "2", track: "1" },
    { ...song, recording: "", id: "next", disc: "1", track: "10" },
    { ...song, recording: "", id: "new", album: "New" },
    { ...song, recording: "", id: "done", album: "Other" },
  ];
  const albums = unfinishedAlbums(
    songs,
    { mbid: { heard: true, lastHeard: 42 }, done: { heard: true } },
    (t) => t.album,
  );
  assert.equal(albums.length, 1);
  assert.equal(albums[0].last, 42);
  assert.deepEqual(
    orderTracks(albums[0].rest).map((t) => t.id),
    ["next", "last"],
  );
});

test("report keeps snapshot names, resolves genre by recording and compares adjacent periods", () => {
  const events = [9, 10, 19, 20].map((at) => ({
    kind: "finish",
    at,
    track: song.recording,
    item: { ...entry(song), artist: "Old name" },
  }));
  const stats = summarize(events, 10, lookup([song]), 20, 0);
  assert.equal(stats.earlier.get("Old name"), 1);
  assert.equal(stats.artists.get("Old name"), 2);
  assert.equal(stats.decades.get("2010-е"), 2);
  assert.equal(stats.genres.get("Trip-Hop"), 2);
  assert.equal(summarize(events, 10, lookup([])).genres.size, 0);
});
