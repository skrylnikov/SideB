import { performers } from "./discography.ts";
import type { Track } from "./player";

export type Lookup = { artist: string; album?: string; year?: number };
type Card = { artist: string; title: string; album: string; year?: number };
type Entry = {
  portrait?: string;
  playable?: Track;
  card: Card;
  stale: boolean;
};
export type ResponseSet = {
  entries: Entry[];
  warnings: string[];
  received: number;
  preview?: "cache" | "live";
};
type Api = (
  path: string,
  body?: unknown,
  signal?: AbortSignal,
  preview?: (data: MeshPreview) => void,
) => Promise<any>;
export type MeshPreview = { preview: "cache" | "live"; hits: { card: Card }[] };
export async function readMeshStream(
  body: ReadableStream<Uint8Array>,
  show: (data: MeshPreview) => void,
) {
  const reader = body.getReader();
  const decoder = new TextDecoder();
  let buffer = "";
  try {
    for (;;) {
      const { value, done } = await reader.read();
      if (done) throw Error("Ответ SiftMesh прерван");
      buffer += decoder.decode(value, { stream: true });
      let end;
      while ((end = buffer.indexOf("\n")) >= 0) {
        const frame = JSON.parse(buffer.slice(0, end));
        buffer = buffer.slice(end + 1);
        if (frame.error) throw Error(frame.error);
        if (!Array.isArray(frame.hits))
          throw Error("Некорректный ответ SiftMesh");
        if (!frame.preview) return frame;
        show(frame);
      }
    }
  } finally {
    reader.releaseLock();
  }
}
type Community = {
  hits: {
    portrait?: string;
    playable?: Track;
    card: Card;
    stale?: boolean;
    authors?: { stale: boolean }[];
  }[];
  partial: boolean;
};
const clean = (s: string) => s.normalize("NFKC").trim().replace(/\s+/gu, " ");
const key = (s: string) => clean(s).toLowerCase().replaceAll("ё", "е");

export function queryText(q: Lookup) {
  return [q.artist, q.album].filter(Boolean).join(" ").trim();
}
export function searchable(text: string) {
  return (
    !/\p{Cc}/u.test(text) &&
    new TextEncoder().encode(text).length <= 192 &&
    (text.match(/[\p{L}\p{N}]/gu)?.length ?? 0) >= 2 &&
    (text.match(/[\p{L}\p{N}]+/gu)?.length ?? 0) <= 12
  );
}

export type SearchConfig = { receive: boolean };
export async function searchMesh(
  api: Api,
  q: Lookup,
  signal: AbortSignal,
  config?: SearchConfig,
  show?: (data: ResponseSet) => void,
): Promise<ResponseSet> {
  const text = queryText(q);
  const out: ResponseSet = { entries: [], warnings: [], received: 0 };
  if (!searchable(text)) {
    out.warnings.push(
      "Для поиска нужны от двух букв или цифр и не более 12 слов и 192 байтов.",
    );
    return out;
  }
  try {
    config ??= await api("siftmesh/community", undefined, signal);
    signal.throwIfAborted();
    if (config?.receive) {
      const data: Community = await api(
        "siftmesh/community/search",
        { text },
        signal,
        show
          ? (frame) => {
              signal.throwIfAborted();
              show({
                preview: frame.preview,
                entries: frame.hits.map(({ card }) => ({ card, stale: false })),
                received: 0,
                warnings: [
                  frame.preview === "cache"
                    ? "Из кеша · Обновляем…"
                    : "Проверяем доступность…",
                ],
              });
            }
          : undefined,
      );
      out.entries.push(
        ...data.hits.map((h) => ({
          card: h.card,
          ...(!h.stale &&
            /^[a-f0-9]{64}$/.test(h.portrait ?? "") && {
              portrait: h.portrait,
            }),
          playable: h.stale ? undefined : h.playable,
          stale: h.authors?.length
            ? h.authors.every((a) => a.stale)
            : !!h.stale,
        })),
      );
      out.received++;
      if (data.partial)
        out.warnings.push("Выдача SiftMesh может быть неполной.");
    } else out.warnings.push("Включите поиск в сообществе SiftMesh.");
  } catch (e) {
    signal.throwIfAborted();
    out.warnings.push(
      e instanceof Error && e.message
        ? e.message
        : "Поиск в SiftMesh недоступен.",
    );
  }
  signal.throwIfAborted();
  return out;
}

// Unknown names with '&' or a comma can be a single band. Only break
// unambiguous guest markers and explicit lists, or a known comma boundary.
function names(credit: string, artist: string) {
  const name = clean(credit);
  if (key(name) === key(artist)) return [name];
  const parts = name
    .replace(/[(\[]\s*(?:feat(?:uring)?|ft)\.?\s+([^()\[\]]+)[)\]]/giu, "; $1")
    .split(/;|\s+(?:feat(?:uring)?|ft)\.?\s+/iu);
  return parts
    .flatMap((part) => {
      const comma = part.split(",").map((s) => s.trim());
      return comma.length === 2 && comma.some((s) => key(s) === key(artist))
        ? comma
        : [part.trim()];
    })
    .filter(Boolean);
}
type Match = "missing" | "local" | "uncertain";
type Row = { card: Card; stale: boolean; matched: boolean };
type Release = {
  id: string;
  album: string;
  year?: number;
  rows: Row[];
  status: Match;
  local?: Track;
};
export function compareMesh(q: Lookup, data: ResponseSet, all: Track[]) {
  const artist = key(q.artist);
  const albums = new Map<string, Release>();
  const peers = new Map<string, string>();
  const own = all.filter(
    (t) =>
      performers(t).some((c) => key(c.name) === artist) ||
      key(t.artist) === artist,
  );
  const localNames = new Set(
    all.flatMap((t) => performers(t).map((c) => key(c.name))),
  );
  const homonyms =
    new Set(
      own.flatMap((t) =>
        performers(t)
          .filter((c) => key(c.name) === artist)
          .map((c) => c.key),
      ),
    ).size > 1;
  for (const { card, stale } of data.entries) {
    const credits = names(card.artist, q.artist);
    if (!credits.some((name) => key(name) === artist)) continue;
    if (
      q.album &&
      (key(card.album) !== key(q.album) ||
        (q.year && card.year && card.year !== q.year))
    )
      continue;
    for (const n of credits)
      if (key(n) !== artist && !localNames.has(key(n))) peers.set(key(n), n);
    const album = key(card.album);
    const id = JSON.stringify([album, card.year, album ? "" : key(card.title)]);
    if (!albums.has(id)) {
      const candidates = own.filter(
        (t) =>
          key(t.album) === album && (album || key(t.title) === key(card.title)),
      );
      const plausible = candidates.filter(
        (t) =>
          !card.year ||
          !t.date?.match(/^\d{4}/) ||
          +t.date.slice(0, 4) === card.year,
      );
      const known = plausible.filter(
        (t) => card.year && t.date?.slice(0, 4) === String(card.year),
      );
      const releases = new Set(
        plausible.map((t) => t.release || key(t.albumArtist || t.artist)),
      );
      const status = homonyms
        ? "uncertain"
        : !plausible.length
          ? "missing"
          : releases.size > 1 || !known.length
            ? "uncertain"
            : "local";
      albums.set(id, {
        id,
        album: card.album,
        year: card.year,
        status,
        local: status === "local" ? known[0] : undefined,
        rows: [],
      });
    }
    const group = albums.get(id)!;
    let row = group.rows.find(
      (r) =>
        key(r.card.title) === key(card.title) &&
        key(r.card.artist) === key(card.artist),
    );
    if (!row) {
      const matched =
        group.status === "local" &&
        own.some(
          (t) =>
            key(t.title) === key(card.title) &&
            key(t.album) === album &&
            t.date?.slice(0, 4) === String(card.year) &&
            key(t.artist) === key(card.artist),
        );
      row = { card, stale, matched };
      group.rows.push(row);
    }
    row.stale &&= stale;
  }
  const order = { missing: 0, uncertain: 1, local: 2 };
  const releases = [...albums.values()].sort(
    (a, b) =>
      order[a.status] - order[b.status] ||
      (b.year ?? 0) - (a.year ?? 0) ||
      a.album.localeCompare(b.album, "ru"),
  );
  return { releases, discoveries: [...peers.values()], homonyms };
}

type Recording = Card & {
  id?: string;
  artistId?: string;
  albumId?: string;
  duration?: number;
};
type Song = Recording & { local?: Track; network?: Track };
type Edition = {
  id: string;
  artistId?: string;
  album: string;
  year?: number;
  songs: Song[];
};

export function catalogAlbums(
  name: string,
  local: Track[],
  catalog: Recording[],
  entries: Entry[],
) {
  const albums = new Map<string, Edition>();
  const candidates = new Map<string, Song[]>();
  const signature = (r: Recording) =>
    JSON.stringify([key(r.album), key(r.title)]);
  function add(r: Recording) {
    const id = JSON.stringify([r.artistId, r.albumId, key(r.album), r.year]);
    if (!albums.has(id))
      albums.set(id, {
        id,
        artistId: r.artistId,
        album: r.album,
        year: r.year,
        songs: [],
      });
    const song: Song = { ...r };
    albums.get(id)!.songs.push(song);
    const k = signature(r);
    if (!candidates.has(k)) candidates.set(k, []);
    candidates.get(k)!.push(song);
    return song;
  }
  function find(r: Recording) {
    const matches =
      candidates
        .get(signature(r))
        ?.filter(
          (s) =>
            (!r.id || !s.id || r.id === s.id) &&
            (!r.year || !s.year || r.year === s.year) &&
            (!r.duration ||
              !s.duration ||
              Math.abs(r.duration - s.duration) <= 3),
        ) ?? [];
    return matches.length === 1
      ? matches[0]
      : (matches.find((s) => !s.id) ?? add(r));
  }
  for (const r of catalog) add(r);
  for (const t of local) {
    const song = find({
      artist: t.artist,
      album: t.album,
      title: t.title,
      year: Number(t.date?.slice(0, 4)) || undefined,
      duration: t.duration,
      id: t.embeat?.id,
    });
    song.local ??= t;
  }
  for (const { card, playable, stale } of entries) {
    if (!names(card.artist, name).some((n) => key(n) === key(name))) continue;
    const song = find(card);
    if (!stale && playable) song.network = playable;
  }
  return [...albums.values()].sort(
    (a, b) =>
      (b.year ?? 0) - (a.year ?? 0) || a.album.localeCompare(b.album, "ru"),
  );
}

// Resolve network names against unique local credits and editions. Keep the
// local file when both sources describe the same song, never rewrite its tags.
export function mergedCatalog(
  local: Track[],
  remote: Track[],
  edition: (t: Track) => string,
) {
  if (!remote.length) return local;
  const artists = new Map<
    string,
    Map<string, ReturnType<typeof performers>[number]>
  >();
  const albums = new Map<string, Map<string, Track>>();
  const songs = new Map<string, Track[]>();
  const album = (t: Track) =>
    JSON.stringify([
      key(t.groupArtist || t.albumArtist || t.artist),
      key(t.album),
    ]);
  const song = (t: Track) =>
    JSON.stringify([key(t.artist), key(t.album), key(t.title)]);
  const year = (t: Track) => t.date?.slice(0, 4);
  const position = (n: string) => Number(n?.split("/")[0]) || 0;
  const same = (a: Track, b: Track) =>
    (!year(a) || !year(b) || year(a) === year(b)) &&
    (!a.duration || !b.duration || Math.abs(a.duration - b.duration) <= 3) &&
    (["track", "disc"] as const).every(
      (k) =>
        !position(a[k]) || !position(b[k]) || position(a[k]) === position(b[k]),
    );
  function remember(t: Track) {
    const id = song(t);
    if (!songs.has(id)) songs.set(id, []);
    songs.get(id)!.push(t);
  }
  for (const t of local) {
    for (const c of performers(t)) {
      const k = key(c.name);
      if (!artists.has(k)) artists.set(k, new Map());
      artists.get(k)!.set(c.key, c);
    }
    const k = album(t);
    if (!albums.has(k)) albums.set(k, new Map());
    albums.get(k)!.set(edition(t), t);
    remember(t);
  }
  const out = [...local];
  for (const t of new Map(remote.map((t) => [t.id, t])).values()) {
    if (songs.get(song(t))?.some((s) => same(s, t))) continue;
    const people = artists.get(key(t.artist));
    const matches = [...(albums.get(album(t))?.values() ?? [])].filter(
      (a) => !year(a) || !year(t) || year(a) === year(t),
    );
    const copy = {
      ...t,
      artists:
        people?.size === 1
          ? [{ ...Array.from(people.values())[0], role: "main" as const }]
          : undefined,
      albumKey:
        matches.length === 1
          ? edition(matches[0])
          : JSON.stringify(["mesh", album(t), year(t)]),
    };
    remember(copy);
    out.push(copy);
  }
  return out;
}

export function catalogTracks(entries: Entry[], q: Lookup) {
  return entries.flatMap(({ card, playable, stale }) => {
    if (
      !playable ||
      stale ||
      key(card.artist) !== key(q.artist) ||
      (q.album && key(card.album) !== key(q.album)) ||
      (q.year && card.year && q.year !== card.year)
    )
      return [];
    return [{ ...playable, date: playable.date || card.year?.toString() }];
  });
}
