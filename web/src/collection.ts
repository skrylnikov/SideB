import type { Track } from "./player";
import { identity, type Profile } from "./wave.ts";
import { performers } from "./discography.ts";

export function indexTracks(tracks: Track[]) {
  const fields = tracks.map((t) =>
    [
      t.title,
      t.artist,
      t.album,
      t.albumArtist,
      t.groupArtist,
      ...performers(t).map((c) => c.name),
      ...(t.participants ?? []).map((c) => c.name),
    ]
      .join(" ")
      .toLowerCase(),
  );
  return (term: string, global: boolean) => {
    if (!global) return tracks.filter((_, i) => fields[i].includes(term));
    const words = term.replaceAll("ё", "е").split(/\s+/);
    return tracks.filter((_, i) => {
      const text = fields[i].replaceAll("ё", "е");
      return words.every((word) => text.includes(word));
    });
  };
}

export type Entry = Pick<
  Track,
  "id" | "title" | "artist" | "album" | "recording" | "origin"
>;
export function entry(t: Track): Entry {
  return {
    id: t.id,
    title: t.title,
    artist: t.artist || "",
    album: t.album || "",
    recording: t.recording || "",
    origin: t.origin,
  };
}
export type Rules = {
  genre: string;
  liked: boolean;
  from?: number;
  to?: number;
  low?: number;
  high?: number;
  plays?: number;
  days?: number;
};
export type List = {
  id?: number;
  version?: number;
  name: string;
  content: { items: Entry[]; rules?: Rules | null };
};
export type Api = (
  path: string,
  body?: unknown,
  signal?: AbortSignal,
) => Promise<any>;
export type EventRow = {
  seq: number;
  at: number;
  track: string;
  kind: "heard" | "finish";
  item: Entry | null;
  seconds: number | null;
  mode: string | null;
};
export function matches(t: Track, r: Rules, taste: Profile, now: number) {
  const p = taste[identity(t)];
  const year = Number(t.date?.slice(0, 4));
  if (
    (r.from != null || r.to != null) &&
    (!year || year < (r.from ?? 0) || year > (r.to ?? 9999))
  )
    return false;
  if (
    (r.low != null || r.high != null) &&
    (t.energy == null ||
      t.energy * 100 < (r.low ?? 0) ||
      t.energy * 100 > (r.high ?? 100))
  )
    return false;
  if (r.days && (!p?.lastHeard || now - p.lastHeard < r.days * 86400000))
    return false;
  return (
    (!r.liked || p?.liked) &&
    (p?.plays ?? 0) >= (r.plays ?? 0) &&
    (t.genre || "").toLowerCase().includes(r.genre.trim().toLowerCase())
  );
}
export function lookup(tracks: Track[]) {
  const map = new Map<string, Track>();
  for (const t of tracks) {
    map.set(t.id, t);
    for (const alias of t.aliases ?? []) map.set(alias, t);
    if (t.recording && !map.has(t.recording)) map.set(t.recording, t);
  }
  return (item: Entry | null, key = "") =>
    map.get(item?.id || key) || map.get(item?.recording || key);
}
const calendar = new Intl.DateTimeFormat("ru-RU", {
  day: "numeric",
  month: "long",
  year: "numeric",
});
export function day(at: number) {
  return calendar.format(at);
}
export function summarize(
  rows: EventRow[],
  since: number,
  find: ReturnType<typeof lookup>,
  until = Infinity,
  previous = since,
) {
  const months = Array<number>(12).fill(0);
  let remote = 0,
    known = 0,
    timed = 0;
  let seconds = 0,
    count = 0;
  const artists = new Map<string, number>(),
    titles = new Map<string, number>(),
    albums = new Map<string, number>(),
    days = new Map<string, number>();
  const earlier = new Map<string, number>();
  const genres = new Map<string, number>(),
    decades = new Map<string, number>();
  const covers = new Map<string, Track>();
  const first = new Map<string, number>();
  const add = (m: Map<string, number>, key: string) =>
    m.set(key, (m.get(key) || 0) + 1);
  for (const row of rows) {
    if (row.kind !== "finish" || row.at >= until) continue;
    const track = find(row.item, row.track);
    const t = row.item || track;
    if (t?.artist)
      first.set(t.artist, Math.min(first.get(t.artist) ?? Infinity, row.at));
    if (row.at < since) {
      if (row.at >= previous && t?.artist) add(earlier, t.artist);
      continue;
    }
    const genre = track?.genre?.trim();
    if (genre) add(genres, genre);
    const year = Number(track?.date?.slice(0, 4));
    if (year >= 1000 && year < 10000)
      add(decades, Math.floor(year / 10) * 10 + "-е");
    if (track?.cover && t?.artist && !covers.has(t.artist))
      covers.set(t.artist, track);
    months[new Date(row.at).getMonth()]++;
    if (row.item) known++;
    if (row.item?.origin) remote++;
    if (row.seconds != null) timed++;
    seconds += row.seconds ?? 0;
    count++;
    add(days, day(row.at));
    if (t?.artist) add(artists, t.artist);
    if (t?.title) add(titles, [t.artist, t.title].filter(Boolean).join(" — "));
    if (t?.album) add(albums, [t.artist, t.album].filter(Boolean).join(" — "));
  }
  const discoveries = [...first]
    .filter(([, at]) => at >= since)
    .map(([name]) => name);
  return {
    earlier,
    genres,
    decades,
    covers,
    seconds,
    count,
    artists,
    titles,
    albums,
    days,
    discoveries,
    months,
    remote,
    known,
    timed,
  };
}

export const collator = new Intl.Collator("ru", { numeric: true });
export function orderTracks(tracks: Track[]) {
  return tracks
    .map((t) => ({
      t,
      key: [
        t.album,
        t.disc?.split("/")[0] || "1",
        t.track?.split("/")[0] || "",
        t.title,
      ].join("/"),
    }))
    .sort((a, b) => collator.compare(a.key, b.key))
    .map(({ t }) => t);
}
export function albumArtist(t: Track) {
  return t.groupArtist || t.albumArtist || t.artist || "Без исполнителя";
}

export function unfinishedAlbums(
  tracks: Track[],
  profile: Profile,
  key: (track: Track) => string,
) {
  const groups = new Map<string, Track[]>();
  for (const t of tracks) {
    if (!t.album && !t.release) continue;
    const id = key(t);
    if (!groups.has(id)) groups.set(id, []);
    groups.get(id)!.push(t);
  }
  return [...groups.values()].flatMap((list) => {
    const rest = list.filter((t) => !profile[identity(t)]?.heard);
    if (!rest.length || rest.length === list.length) return [];
    const last = list.reduce(
      (at, t) => Math.max(at, profile[identity(t)]?.lastHeard ?? 0),
      0,
    );
    return [{ list, rest, last }];
  });
}
