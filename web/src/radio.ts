import type { Track } from "./player";

const various = "89ad4ac3-39f7-470e-963a-56509c546377";
const lower = (s = "") => s.trim().normalize("NFC").toLowerCase();
const split = (s = "") =>
  s
    .split(/[,;]+/)
    .map((x) => x.trim())
    .filter(Boolean);
const ids = (t: Track) =>
  (t.artists?.length
    ? t.artists
        .map((c) => c.key.slice(c.key.indexOf(":") + 1))
        .filter((k) => k !== "various artists")
    : split(lower(t.artistIds))
  ).filter((id) => id !== various);
const artistName = (t: Track) => {
  const name = lower(t.artist);
  return name === "various artists" || lower(t.artistIds) === various
    ? ""
    : name;
};
function sameArtist(a: Track, b: Track) {
  const left = ids(a),
    right = ids(b);
  if (left.length && right.length) return left.some((id) => right.includes(id));
  return !!artistName(a) && artistName(a) === artistName(b);
}
function duplicate(a: Track, b: Track) {
  if (a.id === b.id) return true;
  if (a.recording && b.recording) return a.recording === b.recording;
  return (
    !!lower(a.title) &&
    lower(a.title) === lower(b.title) &&
    !!lower(a.artist) &&
    lower(a.artist) === lower(b.artist) &&
    a.duration > 0 &&
    b.duration > 0 &&
    Math.abs(a.duration - b.duration) <= 2
  );
}
const year = (t: Track) => Number(t.date?.match(/^\d{4}/)?.[0]);
export type Picked = { track: Track; reason: string };
export function recommend(seed: Track, library: Track[]): Picked[] {
  const genres = new Set(split(seed.genre).map(lower));
  const candidates = [];
  for (const track of library) {
    if (duplicate(seed, track)) continue;
    const genre = split(track.genre).find((g) => genres.has(lower(g)));
    const artist = sameArtist(seed, track);
    if (!genre && !artist) continue;
    const era = Math.abs(year(seed) - year(track)) <= 5;
    const score = (genre ? 3 : 0) + (artist ? 2 : 0) + (era ? 1 : 0);
    const reason = [genre, artist && "Общий исполнитель", era && year(track)]
      .filter(Boolean)
      .join(" · ");
    const album =
      track.releaseGroup ||
      track.release ||
      (track.album &&
        JSON.stringify([
          lower(track.albumArtist || track.artist),
          lower(track.album),
        ]));
    const performers = ids(track);
    if (!performers.length && artistName(track))
      performers.push(artistName(track));
    candidates.push({
      track,
      reason,
      album,
      performers,
      score,
      tie: Math.random(),
    });
  }
  candidates.sort((a, b) => b.score - a.score || a.tie - b.tie);
  const albums = new Map<string, number>(),
    artists = new Map<string, number>();
  const result: Picked[] = [];
  let previous: string[] = [];
  while (result.length < 20) {
    let next;
    for (const c of candidates) {
      if (c.album && (albums.get(c.album) ?? 0) >= 2) continue;
      if (c.performers.some((id) => (artists.get(id) ?? 0) >= 3)) continue;
      if (result.some((p) => duplicate(p.track, c.track))) continue;
      next ??= c;
      if (!c.performers.some((id) => previous.includes(id))) {
        next = c;
        break;
      }
    }
    if (!next) break;
    const { track, reason, album, performers } = next;
    result.push({ track, reason });
    previous = performers;
    if (album) albums.set(album, (albums.get(album) ?? 0) + 1);
    for (const id of performers) artists.set(id, (artists.get(id) ?? 0) + 1);
  }
  return result;
}
