import type { Artist, Track } from "./player";
import type { SoundIndex } from "./bandit";

function nameKey(name: string) {
  return "name:" + name.trim().replace(/\s+/gu, " ").toLowerCase();
}

export function performers(t: Track): Artist[] {
  return t.artists?.length
    ? t.artists
    : [{ name: t.artist, key: nameKey(t.artist), id: "", role: "main" }];
}

type Person = {
  key: string;
  name: string;
  tracks: Track[];
  compositions: Track[];
  members: Set<string>;
  bands: Set<string>;
  candidates: string[];
};

export function artistIndex(all: Track[]) {
  const people = new Map<string, Person>();
  const byName = new Map<string, Set<string>>();
  const files = new Map<string, Track>();
  function person(key: string, name: string) {
    if (!people.has(key))
      people.set(key, {
        key,
        name,
        tracks: [],
        compositions: [],
        members: new Set(),
        bands: new Set(),
        candidates: [],
      });
    return people.get(key)!;
  }
  for (const t of all) {
    files.set(t.id, t);
    for (const { key, name } of performers(t)) {
      person(key, name).tracks.push(t);
      const n = nameKey(name);
      if (!byName.has(n)) byName.set(n, new Set());
      byName.get(n)!.add(key);
    }
  }

  // Rosters and composer tags only identify people by name. Keep ambiguous
  // credits separate even if one of the performers also has a name-only key.
  function credit(name: string) {
    const n = nameKey(name);
    const matches = byName.get(n);
    if (matches?.size === 1) return people.get(matches.values().next().value!)!;
    const p = person("credit:" + n, name);
    if (matches && !p.candidates.length) p.candidates = [...matches].sort();
    return p;
  }
  for (const t of all) {
    for (const c of t.participants ?? []) {
      if (!c.name.trim()) continue;
      if (c.role === "composer") {
        const p = credit(c.name);
        if (p.compositions.at(-1) !== t) p.compositions.push(t);
      }
      if (c.role === "member" && c.via && people.has(c.via)) {
        const p = credit(c.name);
        if (p.key === c.via) continue;
        people.get(c.via)!.members.add(p.key);
        p.bands.add(c.via);
      }
    }
  }
  return { people, files, credit };
}

type Index = ReturnType<typeof artistIndex>;

export function discography(
  index: Index,
  artist: string,
  albumKey: (t: Track) => string,
) {
  const p = index.people.get(artist);
  if (!p) return;
  const releases = new Map<string, Track[]>();
  const standalone: Track[] = [];
  const partners = new Map<string, Track[]>();
  const composers = new Set<string>();
  const joint: Track[] = [];
  const featured: Track[] = [];
  for (const t of p.tracks) {
    if (t.album.trim() || t.release) {
      const key = albumKey(t);
      if (!releases.has(key)) releases.set(key, []);
      releases.get(key)!.push(t);
    } else standalone.push(t);
    const credits = performers(t);
    if (credits.length > 1) joint.push(t);
    for (const c of credits) {
      if (c.key === artist) {
        if (c.role === "featured") featured.push(t);
      } else if (c.name) {
        if (!partners.has(c.key)) partners.set(c.key, []);
        partners.get(c.key)!.push(t);
      }
    }
    for (const c of t.participants ?? []) {
      if (c.role !== "composer" || !c.name.trim()) continue;
      const key = index.credit(c.name).key;
      if (key !== artist) composers.add(key);
    }
  }
  const albums = [...releases.entries()].sort(
    ([, a], [, b]) =>
      (b[0].date || "").localeCompare(a[0].date || "") ||
      a[0].album.localeCompare(b[0].album, "ru"),
  );
  const collaborations = [...partners.entries()].sort(
    ([, a], [, b]) => b.length - a.length,
  );
  const solo = [...p.members].flatMap((key) => {
    const member = index.people.get(key)!;
    const tracks = member.tracks.filter((t) => {
      const credits = performers(t);
      return credits.length === 1 && credits[0].role === "main";
    });
    return tracks.length ? [{ member, tracks }] : [];
  });
  return {
    ...p,
    albums,
    standalone,
    collaborations,
    joint,
    featured,
    composers,
    solo,
  };
}

export function similarArtists(
  index: Index,
  artist: string,
  sound?: SoundIndex,
) {
  const scores = new Map<string, number>();
  const tracks = index.people.get(artist)?.tracks;
  if (!sound || !tracks?.length) return [];
  const positions = new Map(sound.ids.map((id, i) => [id, i]));
  for (const t of tracks) {
    const pos = positions.get(t.id);
    if (pos === undefined) continue;
    for (const ranking of Object.values(sound.rankings)) {
      ranking[pos]?.slice(0, 20).forEach((i, rank) => {
        const other = index.files.get(sound.ids[i]);
        if (!other) return;
        const credits = performers(other);
        // A shared recording cannot be the evidence for its own guests.
        if (credits.some((c) => c.key === artist)) return;
        for (const { key, name } of credits) {
          if (name) scores.set(key, (scores.get(key) ?? 0) + 1 / (rank + 1));
        }
      });
    }
  }
  return [...scores]
    .sort(([a, x], [b, y]) => y - x || a.localeCompare(b))
    .slice(0, 5)
    .map(([key]) => key);
}

export type ArtistDetails = {
  bio?: string;
  top?: { key: string; title: string; duration: number }[];
  dates?: Record<string, string>;
};

export function rankedTracks(tracks: Track[], top: ArtistDetails["top"] = []) {
  const ranked = tracks.map((track) => {
    const rank = top.findIndex((entry) =>
      track.recording?.startsWith("deezer:")
        ? track.recording === entry.key
        : entry.title.trim().toLowerCase() ===
            track.title.trim().toLowerCase() &&
          Math.abs(entry.duration - track.duration) <= 4,
    );
    return { track, rank: rank < 0 ? Infinity : rank };
  });
  ranked.sort((a, b) => a.rank - b.rank);
  return {
    tracks: ranked.map((r) => r.track),
    popular: Number.isFinite(ranked[0]?.rank),
  };
}

export function releaseSections(
  albums: [string, Track[]][],
  artist: string,
  dates: ArtistDetails["dates"] = {},
) {
  const releases = albums
    .map(([key, files]) => {
      const first = files[0];
      const owner = first.groupArtist || first.albumArtist || "";
      const guest =
        /^(разные исполнители|сборник|various artists|v\.?a\.?)$/iu.test(
          owner.trim(),
        ) ||
        files.every((t) =>
          performers(t).some((c) => c.key === artist && c.role === "featured"),
        );
      const date =
        files.find((t) => t.date)?.date ||
        (!guest && Object.hasOwn(dates, first.album) ? dates[first.album] : "");
      return { key, files, guest, date };
    })
    .sort((a, b) => b.date.localeCompare(a.date));
  return [releases.filter((r) => !r.guest), releases.filter((r) => r.guest)];
}

export function trackCount(n: number, noun = "трек") {
  const ending =
    n % 100 >= 11 && n % 100 <= 14
      ? "ов"
      : n % 10 === 1
        ? ""
        : n % 10 >= 2 && n % 10 <= 4
          ? "а"
          : "ов";
  return n + " " + noun + ending;
}
