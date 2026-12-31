// Run from the repository root after sh web/build-engine.sh. Only aggregate metrics leave this process.
import { readFileSync } from "node:fs";
import { DatabaseSync } from "node:sqlite";
import { resolve } from "node:path";
import { pathToFileURL } from "node:url";
import assert from "node:assert/strict";

const unseen = process.argv.includes("--unseen-albums");
const modulePath = process.argv.slice(2).find((arg) => !arg.startsWith("--"));
const { engine } = await import(
  pathToFileURL(resolve(modulePath ?? "web/src/engine.ts"))
);
const db = new DatabaseSync("data/sideb.db", { readOnly: true });
const sound = JSON.parse(readFileSync("data/lab.json", "utf8"));
const indexed = new Set(sound.ids);
const seen = new Set();
const tracks = [],
  groups = new Map(),
  albumsByTrack = [],
  labels = [];
for (const { id, metadata } of db
  .prepare("SELECT id,metadata FROM catalog_files ORDER BY id")
  .iterate()) {
  const { artist, genre, recording, energy, album } = JSON.parse(metadata);
  const key = recording || id;
  if (!indexed.has(id) || seen.has(key) || !genre || !artist) continue;
  seen.add(key);
  const i = tracks.length;
  // No artist, album or genre is exposed to the engine in this acoustic test.
  tracks.push({ id, recording, energy });
  labels.push(genre);
  albumsByTrack.push(album);
  if (!groups.has(genre)) groups.set(genre, new Map());
  const albums = groups.get(genre);
  if (!albums.has(album)) albums.set(album, []);
  albums.get(album).push(i);
}
db.close();
const pools = [...groups.values()]
  .filter((g) => g.size >= (unseen ? 5 : 4))
  .map((g) => [...g.values()]);
assert.ok(pools.length >= 2, "Need two tagged genres with four albums each");
let sessions = 0,
  same = 0,
  other = 0,
  either = 0;
const rounds = process.argv.includes("--repeat") ? 5 : 1;
for (let run = 0; run < rounds; run++)
  for (const a of pools)
    for (const b of pools) {
      if (a === b) continue;
      const seed = ++sessions;
      const sample = (g, n) => {
        const album = g[(seed + n + run) % g.length];
        return album[run === 0 ? 0 : (seed * 7 + run * 13 + n) % album.length];
      };
      const liked = [sample(a, 0), sample(a, 1), sample(b, 0), sample(b, 1)];
      const key = (i) => tracks[i].recording || tracks[i].id;
      const taste = Object.fromEntries(
        liked.map((i) => [key(i), { liked: true }]),
      );
      const recent = [tracks[sample(a, 2)], tracks[sample(a, 3)]];
      const seedAlbums = new Set(
        [...liked, sample(a, 2), sample(a, 3)].map((i) => albumsByTrack[i]),
      );
      const excluded = unseen
        ? tracks.flatMap((_, i) =>
            seedAlbums.has(albumsByTrack[i]) ? [key(i)] : [],
          )
        : Object.keys(taste);
      const seeds = new Set(
        [...liked.map((i) => tracks[i]), ...recent].map((t) => t.id),
      );
      const input = {
        tracks,
        profile: { taste },
        recent,
        seed,
        sound: {
          ids: sound.ids,
          rankings: Object.fromEntries(
            Object.entries(sound.rankings).map(([m, rows]) => [
              m,
              rows.map((r, i) => (seeds.has(sound.ids[i]) ? r : [])),
            ]),
          ),
        },
        excluded,
        limit: 5,
      };
      const picks = (change) => {
        const result = engine(0, { ...input, change });
        assert.equal(result.length, 5);
        assert.equal(new Set(result.map((p) => key(p.index))).size, 5);
        if (unseen)
          assert.ok(
            result.every((p) => !seedAlbums.has(albumsByTrack[p.index])),
          );
        return result.map((p) => labels[p.index]);
      };
      const x = labels[liked[0]],
        y = labels[liked[2]];
      const normal = picks(false),
        switched = picks(true);
      same += normal.filter((g) => g === x).length;
      other += switched.filter((g) => g === y).length;
      either += switched.filter((g) => g === x || g === y).length;
    }
const share = (count) => +((100 * count) / (sessions * 5)).toFixed(2);
console.log({
  tracks: tracks.length,
  genres: pools.length,
  sessions,
  unseen,
  continueGenrePct: share(same),
  switchToSecondGenrePct: share(other),
  switchToEitherLikedGenrePct: share(either),
});
