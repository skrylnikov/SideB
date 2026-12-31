import { engine } from "./engine.ts";
import type { Model, SoundIndex } from "./bandit.ts";
import type { Track } from "./player";
export const modes = [
  "Для меня",
  "Спокойнее",
  "Бодрее",
  "Незнакомое",
  "Давно не слушал",
] as const;
export type Mode = (typeof modes)[number];
export type Taste = {
  liked?: boolean;
  hidden?: boolean;
  plays?: number;
  year?: number;
  yearly?: number;
  heard?: boolean;
  lastHeard?: number;
  snoozedUntil?: number;
};
export type Profile = Record<string, Taste>;
export const identity = (t: Track) => t.recording || t.id;
export const albumId = (t: Track) =>
  t.originalAlbum ||
  t.release ||
  JSON.stringify([t.groupArtist || t.albumArtist || t.artist, t.album || t.id]);
export function edition(t: Track, profile: Profile, favorite: boolean) {
  const item = profile[identity(t)] || {};
  const year = new Date().getFullYear();
  const plays = item.plays || 0;
  if (
    item.year === year &&
    (item.yearly || 0) >= 10 &&
    Object.values(profile).every(
      (p) => p.year !== year || (p.yearly || 0) <= (item.yearly || 0),
    )
  )
    return "Золото";
  if (item.liked && plays >= 5) return "Брызги";
  if (plays >= 3) return "Мрамор";
  if (favorite) return "Прозрачный";
  return item.liked ? "Цветной" : "Классика";
}
const day = 86400000;
export function rediscoverable(p: Taste | undefined, now = Date.now()) {
  return !!p?.lastHeard && !p.hidden && now - p.lastHeard >= 7 * day;
}
const tokens = (s = "") =>
  s
    .toLowerCase()
    .split(/[,;]+/)
    .map((x) => x.trim())
    .filter(Boolean);
export function artistKey(t: Track) {
  return (
    t.artists?.find((a) => a.role === "main")?.key ||
    tokens(t.artistIds)[0] ||
    t.artist?.trim().toLowerCase() ||
    ""
  );
}
export const activities = {
  general: "Общий профиль",
  clock: "По времени суток",
  work: "Работа",
  sport: "Тренировка",
  rest: "Отдых",
};
export type Activity = keyof typeof activities;
export function situation(
  activity: Activity,
  dates: boolean,
  hour = new Date().getHours(),
) {
  if (activity === "general") return undefined;
  if (activity !== "clock") return activity;
  if (!dates) return undefined;
  return hour < 6
    ? "night"
    : hour < 12
      ? "morning"
      : hour < 18
        ? "day"
        : "evening";
}
export function localModel(base: Model, context?: Model) {
  return context && context.count >= 8 ? context : base;
}
export type Options = {
  discovery?: number | null;
  excluded?: ReadonlySet<string>;
  less?: Record<string, string>;
  anchor?: Track;
  mood?: number;
  favorites?: ReadonlySet<string>;
  skipped?: ReadonlySet<string>;
  discovered?: ReadonlySet<string>;
  now?: number;
  model?: Model;
  sound?: SoundIndex;
  meshOrder?: string[];
};
export type Pick = { track: Track; reason: string; context: number[] };
export function recommendNext(
  tracks: Track[],
  mode: Mode,
  profile: Profile,
  recent: Track[],
  failed: Set<string>,
  change = false,
  options: Options = {},
): Pick | undefined {
  const item = (t: Track) => ({
    id: t.id,
    recording: t.recording,
    artist: t.artist ?? "",
    artists: t.artists,
    artistIds: t.artistIds,
    albumKey: t.albumKey ?? albumId(t),
    originalAlbum: albumId(t),
    genre: t.genre,
    energy: t.energy,
  });
  const anchor = options.anchor?.id ?? recent.at(-1)?.id;
  let sound = options.sound;
  if (sound && anchor) {
    const seeds = new Set([anchor]);
    if (change || options.skipped?.size)
      for (const t of recent.slice(-2)) seeds.add(t.id);
    if (mode === "Для меня" && !options.anchor && options.mood == null) {
      for (const t of tracks) {
        const p = profile[identity(t)];
        if (p?.liked || (p?.plays ?? 0) >= 2) seeds.add(t.id);
      }
    }
    const ids = sound.ids;
    sound = {
      ids,
      rankings: Object.fromEntries(
        Object.entries(sound.rankings).map(([method, rows]) => [
          method,
          rows.map((row, i) => (seeds.has(ids[i]) ? row : [])),
        ]),
      ),
    };
  }
  const [pick] = engine<{ index: number; reason: string; context: number[] }[]>(
    0,
    {
      tracks: tracks.map(item),
      recent: recent.map(item),
      mode: modes.indexOf(mode),
      profile: {
        taste: profile,
        model: options.model,
        lessArtists: options.less,
        albums: Array.from(options.favorites ?? []),
      },
      seed: Math.floor(Math.random() * 2 ** 32),
      now: Math.floor(options.now ?? Date.now()),
      limit: 1,
      allowRepeats: true,
      change,
      discovery: options.discovery ?? undefined,
      anchor: options.anchor && !change ? item(options.anchor) : undefined,
      targetEnergy: options.mood,
      sound,
      meshOrder: options.meshOrder,
      failed: [...failed],
      skipped: Array.from(options.skipped ?? []),
      excluded: Array.from(options.excluded ?? []),
      discovered: Array.from(options.discovered ?? []),
    },
  );
  if (!pick) return;
  const track = tracks[pick.index];
  const reason = track.origin
    ? track.origin + " · " + pick.reason
    : pick.reason;
  return { track, reason, context: pick.context };
}
export function choose(...args: Parameters<typeof recommendNext>) {
  return recommendNext(...args)?.track;
}
