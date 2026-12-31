import test from "node:test";
import assert from "node:assert/strict";
import { artistIndex, discography, similarArtists } from "./src/discography.ts";

const artist = (name, id = name, role = "main") => ({
  name,
  key: "id:" + id,
  role,
  id,
});
const band = artist("Орбита"),
  solo = artist("Ася", "itunes:1"),
  guest = artist("Лада", "2", "featured");
const member = { name: "  АСЯ ", role: "member", via: band.key };
const composer = { name: "Ася", role: "composer" };
const track = (id, artists, participants = [], release = "") => ({
  id,
  artists,
  participants,
  album: release ? "Сборник" : "",
  release,
});
const profile = (index, key) => discography(index, key, (t) => t.release);

test("Membership is independent of performance, composition and solo work", () => {
  const joint = track("1", [band, guest], [member, composer]);
  const album = track("2", [band], [member]);
  const own = track("3", [solo]);
  const duet = track("4", [solo, guest]);
  const index = artistIndex([joint, album, own, duet]);
  const bandPage = profile(index, band.key);
  assert.deepEqual([...bandPage.members], [solo.key]);
  assert.deepEqual(
    bandPage.solo.map((s) => s.tracks),
    [[own]],
  );
  assert.deepEqual(bandPage.collaborations, [[guest.key, [joint]]]);
  assert.deepEqual(bandPage.joint, [joint]);
  assert.deepEqual(profile(index, guest.key).featured, [joint, duet]);
  const page = profile(index, solo.key);
  assert.deepEqual([...page.bands], [band.key]);
  assert.deepEqual(page.tracks, [own, duet]);
  assert.deepEqual(page.compositions, [joint]);
});

test("An unrecorded member can link multiple bands without inventing solo credits", () => {
  const other = artist("Океан");
  const index = artistIndex([
    track("1", [band], [member]),
    track("2", [other], [{ ...member, via: other.key }]),
  ]);
  const group = profile(index, band.key);
  assert.deepEqual(group.solo, []);
  const p = profile(index, [...group.members][0]);
  assert.deepEqual(p.tracks, []);
  assert.deepEqual([...p.bands], [band.key, other.key]);
});

test("Namesakes stay separate, including a performer with only a name key", () => {
  const other = artist("Ася", "itunes:2");
  const unknown = { ...solo, key: "name:ася", id: "" };
  const artists = [solo, other, unknown];
  const index = artistIndex([
    track("0", [band], [member, composer]),
    ...artists.map((a) => track(a.key, [a])),
  ]);
  const group = profile(index, band.key);
  const unresolved = profile(index, [...group.members][0]);
  assert.deepEqual(unresolved.candidates, artists.map((a) => a.key).sort());
  assert.deepEqual(group.solo, []);
  for (const a of artists) {
    const p = profile(index, a.key);
    assert.deepEqual(p.compositions, []);
    assert.equal(p.bands.size, 0);
    assert.equal(p.tracks.length, 1);
  }
});

test("Keeps distinct editions and standalone recordings, even for one title", () => {
  const a = track("a", [band], [], "standard"),
    b = track("b", [band], [], "deluxe"),
    c = track("c", [band]);
  a.date = "2020";
  b.date = "2025";
  const p = profile(artistIndex([a, b, c]), band.key);
  assert.deepEqual(p.albums, [
    ["deluxe", [b]],
    ["standard", [a]],
  ]);
  assert.deepEqual(p.standalone, [c]);
});

test("Local sound neighbours ignore missing files and the artist's collaborations", () => {
  const other = artist("Марк");
  const index = artistIndex([
    track("a", [band]),
    track("b", [band, guest]),
    track("c", [solo]),
    track("d", [other]),
  ]);
  assert.deepEqual(similarArtists(index, band.key), []);
  assert.deepEqual(
    similarArtists(index, band.key, {
      ids: ["a", "b", "c", "d", "gone"],
      rankings: {
        first: [[0, 1, 4, 2, 3], [2]],
        second: [
          [3, 2],
          [2, 1],
        ],
      },
    }),
    [solo.key, other.key],
  );
});

test("Provider order, date fallback and guest credits stay separate from the library", async () => {
  const { rankedTracks, releaseSections } =
    await import("./src/discography.ts");
  const a = {
    ...track("a", [band], [], "a"),
    album: "Old",
    title: "Song",
    recording: "deezer:1",
    duration: 200,
    date: "2019",
  };
  const b = { ...a, id: "b", recording: "", album: "New", date: "" };
  const c = {
    ...a,
    id: "c",
    recording: "deezer:3",
    albumArtist: "Разные исполнители",
  };
  const d = { ...a, id: "d", recording: "", duration: 250, artists: [guest] };
  const input = [c, d, b, a];
  const result = rankedTracks(input, [
    { key: "deezer:1", title: "Other", duration: 197 },
    { key: "deezer:2", title: "Song", duration: 201 },
  ]);
  assert.deepEqual(result.tracks, [a, b, c, d]);
  assert.ok(result.popular);
  assert.equal(
    rankedTracks([c, d], [{ key: "deezer:1", title: "Song", duration: 201 }])
      .popular,
    false,
  );
  const [main, other] = releaseSections(
    input.map((t) => [t.id, [t]]),
    guest.key,
    { New: "2024-01-01" },
  );
  assert.deepEqual(
    main.map((r) => r.key),
    ["b", "a"],
  );
  assert.deepEqual(
    other.map((r) => r.key),
    ["c", "d"],
  );
  assert.equal(b.date, "");
});
