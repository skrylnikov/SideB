import { createMeshLookup, networkEnabled, networkState } from "./meshLookup";
import { ListeningProgress } from "./listeningProgress";
import { WavePlanner } from "./wavePlanner";
import { planQueue, type Plan } from "./waveQueue";
import { Transport } from "./transport";
import { connectMedia } from "./mediaSession";
import { playback, quality } from "./quality";
import { entry } from "./collection";
import {
  contexts,
  lessArtists,
  record,
  taste,
  learner,
  favorites,
  rememberDates,
} from "./listener";
export { taste, learner, favorites, rememberDates } from "./listener";
import {
  initial as initialModel,
  observe,
  vector,
  type SoundIndex,
} from "./bandit";
import { scratch, setLevel, effects, scratching } from "./stylus";
import {
  activities,
  situation,
  localModel,
  type Activity,
  type Pick,
  identity,
  modes,
  type Profile,
  type Mode,
} from "./wave";
import { atom, computed } from "nanostores";
import { fromMesh, audioUrl } from "./meshWave";
export type Artist = {
  name: string;
  key: string;
  id: string;
  role: "featured" | "main";
};
export type Participant = {
  name: string;
  key: string;
  role: Artist["role"] | "composer" | "member";
  via?: string;
};
export type Track = {
  aliases?: string[];
  embeat?: { id: string; isrc?: string; tempo?: number; energy?: number };
  participants?: Participant[];
  composerOverride?: string[];
  added?: number | null;
  origin?: "Mac" | "Synology" | "SiftMesh";
  meshVersion?: string;
  portrait?: string;
  lineage?: { format: string; rate: number }[];
  variants?: {
    format: string;
    rate: number;
    parents?: { format: string; rate: number }[];
  }[];
  artists?: Artist[];
  credits?: { name: string; id: string; featured: boolean }[];
  artistSource?: string;
  id: string;
  title: string;
  artist: string;
  album: string;
  albumArtist: string;
  date?: string;
  genre?: string;
  energy?: number | null;
  artistIds?: string;
  albumArtistIds?: string;
  releaseGroup?: string;
  check?: "matched" | "review" | "missing" | "retry" | "review_retry" | null;
  originalAlbum?: string;
  albumKey?: string;
  groupArtist?: string;
  pathSources?: Record<string, "folder" | "filename">;
  checkDetails?: {
    source?: string;
    reason: string;
    error?: string;
    choices?: {
      release: string;
      album: string;
      albumArtist: string;
      count: number;
      date: string;
      label?: string;
      country?: string;
    }[];
  }[];
  source: string;
  revision: number;
  disc: string;
  track: string;
  recording: string;
  release: string;
  format: string;
  duration: number;
  cover: boolean;
  coverHue?: number | null;
  coverState?: "color" | "neutral" | "missing" | "error" | null;
};
export const library = atom<Track[]>([]),
  playing = atom(false),
  position = atom(0),
  message = atom(""),
  queue = atom<string[]>([]),
  index = atom(-1);
export const wave = atom<Mode | null>(null);
export const reasons = atom<Record<string, string>>({});
export {
  networkEnabled,
  networkState,
  networkAvailable,
  albumShares,
  type AlbumShare,
} from "./meshLookup";
export const fetchingTrack = atom(false);
const remoteTracks = atom<Track[]>([]);
export const playable = computed([library, remoteTracks], (local, remote) => [
  ...local,
  ...remote,
]);
export const playableById = computed(
  playable,
  (tracks) => new Map(tracks.map((t) => [t.id, t])),
);
const mesh = createMeshLookup(
  () => (wave.get() ? current()?.id : undefined),
  (remote, changed) => {
    keepRemote(remote, false);
    if (changed) refill();
  },
);
export function toggleNetwork() {
  networkEnabled.set(!networkEnabled.get());
  localStorage.setItem("sideb.meshWave", networkEnabled.get() ? "on" : "off");
  mesh.refreshNetwork();
  if (wave.get()) refill();
}
const skipped = new Set<string>();
const discovered = new Set<string>();
export function toggleDates() {
  rememberDates.set(!rememberDates.get());
  record({ kind: "dates", value: rememberDates.get() });
}
export function clearDates() {
  const profile = { ...taste.get() };
  for (const [id, p] of Object.entries(profile)) {
    const { lastHeard, ...rest } = p;
    profile[id] = rest;
  }
  taste.set(profile);
  record({ kind: "clearDates" });
  reasons.set({});
  if (wave.get() === "Давно не слушал") {
    wave.set("Для меня");
  }
  if (wave.get()) refill();
  else save();
}
export function toggleAlbum(album: string) {
  const a = favorites.get();
  const next = a.includes(album) ? a.filter((x) => x !== album) : [...a, album];
  favorites.set(next);
  record({ kind: "album", track: album, value: next.includes(album) });
  if (wave.get()) refill();
}
const failed = new Set<string>();
let skips = 0;
const listening = new ListeningProgress();
export const soundIndex = atom<SoundIndex | undefined>(undefined);
type Decision = { id: string; context: number[]; situation?: string };
type IndexStatus = {
  stage?: string;
  done?: number;
  total?: number;
  clap?: number;
  failures?: number;
  revision?: string;
};
export const indexStatus = atom<IndexStatus>({});
type Trial = { id: string; fresh: boolean; result?: "skip" | "finish" };
export const waveStats = atom<Trial[]>([]);
let activeTrial: Trial | undefined;
function observeTrial(result: "skip" | "finish") {
  if (!activeTrial) return;
  waveStats.set(
    waveStats.get().map((t) => (t === activeTrial ? { ...t, result } : t)),
  );
  activeTrial = undefined;
}
let loadedRevision: string | undefined;
export function refreshIndex(info: IndexStatus) {
  indexStatus.set(info);
  if (info.revision && info.revision !== loadedRevision)
    void loadSound(info.revision);
}
const savedActivity = localStorage.getItem("sideb.activity") || "general";
const savedDiscovery = localStorage.getItem("sideb.discovery");
export const activity = atom<Activity>(
  Object.hasOwn(activities, savedActivity)
    ? (savedActivity as Activity)
    : "general",
);
export const discovery = atom<number | null>(
  savedDiscovery !== null &&
    Number(savedDiscovery) >= 0 &&
    Number(savedDiscovery) <= 100
    ? Number(savedDiscovery)
    : null,
);
export const focusTrack = atom<Track | undefined>(),
  mood = atom<number | undefined>(),
  excluded = atom(new Set<string>());
function currentSituation() {
  return situation(activity.get(), rememberDates.get());
}
export function personalization() {
  const key = currentSituation();
  return {
    model: localModel(learner.get(), key ? contexts.get()[key] : undefined),
    discovery: discovery.get(),
    less: lessArtists.get(),
    anchor: focusTrack.get(),
    mood: mood.get(),
    excluded: excluded.get(),
  };
}
export function adjustDiscovery(value: number | null) {
  discovery.set(value);
  if (value === null) localStorage.removeItem("sideb.discovery");
  else localStorage.setItem("sideb.discovery", String(value));
  refill();
}
export function setActivity(value: Activity) {
  activity.set(value);
  localStorage.setItem("sideb.activity", value);
  refill();
}
export function reduceArtist(key: string, name: string) {
  const less = { ...lessArtists.get() };
  const value = !Object.hasOwn(less, key);
  if (value) less[key] = name;
  else delete less[key];
  lessArtists.set(less);
  record({ kind: "lessArtist", track: key, from: name, value });
  refill();
}
export function steer(t: Track, action: "later" | "week" | "sound" | "mood") {
  if (action === "sound")
    focusTrack.set(focusTrack.get()?.id === t.id ? undefined : t);
  if (action === "mood")
    mood.set(mood.get() == null ? (t.energy ?? undefined) : undefined);
  if (action === "later")
    excluded.set(new Set([...excluded.get(), identity(t)]));
  if (action === "week") snooze(identity(t), Date.now() + 7 * 86400000);
  else refill();
  if (
    (action === "week" || action === "later") &&
    wave.get() &&
    current()?.id === t.id
  )
    advance(1);
}
export function snooze(id: string, until: number) {
  taste.set({
    ...taste.get(),
    [id]: { ...taste.get()[id], snoozedUntil: until },
  });
  record({ kind: "snooze", track: id, until });
  refill();
}
export function clearSteering() {
  focusTrack.set(undefined);
  mood.set(undefined);
  excluded.set(new Set());
  refill();
}

let decision: Decision | undefined, upcoming: Decision | undefined;

function learn(event: "like" | "hide" | "finish") {
  const t = current();
  if (!wave.get() || !decision || !t || decision.id !== t.id) return;
  if (!listening.started && event === "finish") return;
  const { context, situation } = decision;
  if (
    situation &&
    (rememberDates.get() || ["work", "sport", "rest"].includes(situation))
  ) {
    const models = contexts.get();
    contexts.set({
      ...models,
      [situation]: observe(models[situation] ?? initialModel(), context, event),
    });
  }
  const model = observe(learner.get(), context, event);
  decision = undefined;
  learner.set(model);
  save();
  return { context, situation };
}
export function resetLearning() {
  learner.set(initialModel());
  contexts.set({});
  record({ kind: "reset" });
  decision = undefined;
  if (wave.get()) refill();
}
let request = 0;
async function loadSound(revision?: string) {
  const token = ++request;
  try {
    const r = await fetch("/api/lab", { cache: "no-store" });
    if (!r.ok) return;
    const data = await r.json();
    if (token !== request || !Array.isArray(data?.ids) || !data.rankings)
      return;
    loadedRevision = revision;
    soundIndex.set(data);
    if (wave.get() && !upcoming && !queue.get()[index.get() + 1]) refill();
  } catch {
    /* Local sound analysis is optional. */
  }
}
function mark(t: Track, patch: Profile[string]) {
  const id = identity(t);
  const next = { ...taste.get(), [id]: { ...taste.get()[id], ...patch } };
  taste.set(next);
}
function current() {
  return playableById.get().get(queue.get()[index.get()]);
}
export function like(t: Track) {
  skipped.delete(identity(t));
  const liked = !taste.get()[identity(t)]?.liked;
  const context = liked && current()?.id === t.id ? learn("like") : undefined;
  record({
    kind: "like",
    track: identity(t),
    value: liked,
    ...context,
    mode: wave.get(),
  });
  mark(t, { liked, hidden: false });
  if (wave.get()) refill();
}
export function hide(t: Track) {
  const hidden = !taste.get()[identity(t)]?.hidden;
  mark(t, { hidden, liked: false });
  const advanceHidden = hidden && wave.get() && current()?.id === t.id;
  const context = advanceHidden ? learn("hide") : undefined;
  record({
    kind: "hide",
    track: identity(t),
    value: hidden,
    ...context,
    mode: wave.get(),
  });
  if (advanceHidden) {
    refill();
    advance(1);
  } else if (wave.get()) refill();
}
function plan(mode: Mode, ids: string[]): Plan {
  const byId = playableById.get();
  return {
    mode,
    recent: ids
      .slice(-80)
      .map((id) => byId.get(id))
      .filter((t): t is Track => !!t),
    profile: taste.get(),
    failed,
    neighbours: mesh.neighbours,
    options: {
      favorites: new Set(favorites.get()),
      skipped,
      discovered,
      ...personalization(),
      sound: soundIndex.get(),
    },
  };
}

const planner = new WavePlanner();

// Only this prefix belongs to the listener. Automatic picks may be replaced.
export const pinned = atom(0);
export function enqueue(t: Track, first: boolean) {
  if (!current()) {
    start([t]);
    return;
  }
  registerRemote([t]);
  const q = queue.get().slice();
  const end = wave.get() ? index.get() + 1 + pinned.get() : q.length;
  q.splice(first ? index.get() + 1 : end, 0, t.id);
  queue.set(q);
  if (wave.get()) {
    pinned.set(pinned.get() + 1);
    refill();
  } else save();
}
export function editQueue(from: number, to?: number) {
  const q = queue.get().slice();
  const end = wave.get() ? index.get() + 1 + pinned.get() : q.length;
  if (
    from <= index.get() ||
    from >= end ||
    (to !== undefined && (to <= index.get() || to >= end))
  )
    return;
  const [id] = q.splice(from, 1);
  if (to !== undefined) q.splice(to, 0, id);
  else if (wave.get()) pinned.set(pinned.get() - 1);
  queue.set(q);
  if (wave.get()) refill();
  else save();
}
function refill(change = false, immediate = false) {
  const mode = wave.get();
  if (!mode) return;
  planner.cancel();
  const previous = queue.get();
  const cut = index.get() + 1;
  const q = queue.get().slice(0, cut);
  if (pinned.get()) {
    const available = playableById.get();
    const manual = queue
      .get()
      .slice(cut, cut + pinned.get())
      .filter((id) => available.has(id));
    pinned.set(manual.length);
    q.push(...manual);
  }
  const why: Record<string, string> = {};
  for (const id of q) if (reasons.get()[id]) why[id] = reasons.get()[id];
  const situation = currentSituation();
  const done = (picks: Pick[]) => {
    if (
      wave.get() !== mode ||
      queue.get() !== previous ||
      index.get() + 1 !== cut
    )
      return;
    const first = picks[0];
    upcoming = first && {
      id: first.track.id,
      context: first.context,
      situation,
    };
    for (const next of picks) {
      q.push(next.track.id);
      if (next.track.id !== q[index.get()]) why[next.track.id] = next.reason;
    }
    reasons.set(why);
    queue.set(q);
    save();
    if (picks.length) checkUpcoming();
  };
  if (pinned.get()) return done([]);
  const request = plan(mode, q);
  if (change || immediate)
    return done(planQueue(library.get(), request, 2, change));
  planner.schedule(library.get(), request, done);
}
// A different device can postpone an already scheduled automatic pick.
function checkUpcoming() {
  if (!wave.get() || pinned.get()) return;
  const id = queue.get()[index.get() + 1];
  if (!id) return;
  const t = playableById.get().get(id);
  const p = t && taste.get()[identity(t)];
  if (!t || p?.hidden || (p?.snoozedUntil ?? 0) > Date.now()) refill();
}
taste.listen(checkUpcoming);
export function tune(mode: Mode, change = false, seed?: Track) {
  failed.clear();
  skipped.clear();
  skips = 0;
  // A manual queue may start at any row. Its earlier rows never played.
  const active = current();
  const prior = wave.get()
    ? queue.get().slice(0, index.get() + 1)
    : active
      ? [active.id]
      : [];
  if (change || seed) {
    focusTrack.set(undefined);
    mood.set(undefined);
  }
  if (mode === "Незнакомое") discovered.clear();
  const pick = seed
    ? { track: seed, reason: "Волна по треку" }
    : planQueue(library.get(), plan(mode, prior), 1, change)[0];
  if (!pick) {
    message.set(
      mode === "Незнакомое"
        ? "Новых треков пока нет"
        : mode === "Давно не слушал"
          ? "Здесь появятся треки, которые вы не слушали хотя бы неделю"
          : "Нет доступных треков для волны",
    );
    return;
  }
  const next = pick.track;
  const keep = seed && seed.id === active?.id;
  reasons.set({ [next.id]: pick.reason });
  pinned.set(0);
  wave.set(mode);
  const history = prior.slice(-49);
  if (history.at(-1) !== next.id) history.push(next.id);
  queue.set(history);
  upcoming = undefined;
  decision =
    "context" in pick
      ? { id: next.id, context: pick.context, situation: currentSituation() }
      : undefined;
  if (keep) {
    index.set(history.length - 1);
    mesh.refreshNetwork();
    if (audio.paused) play();
  } else select(history.length - 1, true, 0, decision);
  refill();
}
const audio = new Transport();
let shuffled = false;
function canStreamPCM(t: Track) {
  return (
    !!t.meshVersion ||
    playback(false).startsWith("opus") ||
    /^(flac|mp3|opus)$/i.test(t.format)
  );
}
const showMedia = connectMedia(audio, move, play, (at) => seek(at, false));
export function albumKey(t: Track) {
  return (
    t.albumKey ||
    t.release ||
    JSON.stringify([t.album, t.albumArtist || t.artist])
  );
}
type Sleep = number | "track" | "album" | null;
export const sleep = atom<Sleep>(null);
let alarm: number | undefined;
export function setSleep(value: Sleep) {
  window.clearTimeout(alarm);
  sleep.set(value);
  if (typeof value === "number")
    alarm = window.setTimeout(
      () => {
        setSleep(null);
        audio.pause();
      },
      Math.max(0, value - Date.now()),
    );
}

const initialVolume = Number(localStorage.getItem("sideb.volume") ?? 100);
export const volume = atom(
  initialVolume >= 0 && initialVolume <= 100 ? initialVolume : 100,
);
let previous = volume.get() || 100;
function balance() {
  const duck = effects.get() && scratching.get() && !!window.AudioContext;
  audio.volume = (volume.get() / 100) * (duck ? 0.35 : 1);
}
effects.listen(balance);
scratching.listen(balance);
volume.subscribe((value) => {
  if (value) previous = value;
  setLevel(value);
  balance();

  localStorage.setItem("sideb.volume", String(value));
});
export function mute() {
  volume.set(volume.get() ? 0 : previous);
}
let fallback = false,
  restored = false,
  lastSave = 0;
function save() {
  localStorage.setItem(
    "sideb",
    JSON.stringify({
      wave: wave.get(),
      pinned: pinned.get(),
      listened: listening.seconds,
      counted: listening.counted,
      decision,
      upcoming,
      reasons: reasons.get(),
      discovered: wave.get() === "Незнакомое" ? [...discovered] : [],
      queue: queue.get(),
      shuffled,
      remote: remoteTracks.get().filter((t) => queue.get().includes(t.id)),
      index: index.get(),
      at: position.get(),
    }),
  );
}
export function update(tracks: Track[]) {
  const previous = new Map(library.get().map((t) => [t.id, t]));
  // Carry reactions over when a local recording first receives a MusicBrainz ID.
  const profile = { ...taste.get() };
  let changed = false;
  for (const t of tracks) {
    const old = previous.get(t.id);
    const from = old ? identity(old) : t.id;
    const to = identity(t);
    if (from !== to && profile[from] && !profile[to]) {
      record({ kind: "identity", from, track: to, value: from === t.id });
      profile[to] = profile[from];
      if (from === t.id) delete profile[from];
      changed = true;
    }
  }
  if (changed) {
    taste.set(profile);
  }
  const aliases = new Map<string, string>();
  for (const t of tracks)
    for (const id of t.aliases ?? []) aliases.set(id, t.id);
  const resolve = (id: string) => aliases.get(id) ?? id;
  if (queue.get().some((id) => aliases.has(id)))
    queue.set(queue.get().map(resolve));
  library.set(tracks);
  if (
    !indexStatus.get().revision &&
    tracks.length &&
    (!previous.size || previous.size !== tracks.length)
  )
    void loadSound();
  if (restored && (pinned.get() || planner.pending)) refill();
  if (restored || !tracks.length) return;
  restored = true;
  if (tracks.some(canStreamPCM)) audio.prepare();
  void mesh.inspectNetwork();
  try {
    const s = JSON.parse(localStorage.getItem("sideb") || "null");
    if (Array.isArray(s?.queue)) s.queue = s.queue.map(resolve);
    if (Array.isArray(s?.remote)) remoteTracks.set(s.remote.map(fromMesh));
    if (
      s &&
      Array.isArray(s.queue) &&
      playableById.get().has(s.queue[s.index])
    ) {
      if (modes.includes(s.wave)) {
        wave.set(s.wave);
        if (
          Number.isInteger(s.pinned) &&
          s.pinned > 0 &&
          s.pinned < s.queue.length - s.index
        )
          pinned.set(s.pinned);
        reasons.set(s.reasons || {});
        for (const id of s.discovered || []) discovered.add(id);
      }
      shuffled = s.shuffled === true;
      queue.set(s.queue);
      const valid = (d: Decision, i: number) =>
        wave.get() && d?.id === s.queue[i] && vector(d?.context)
          ? d
          : undefined;
      upcoming = valid(s.upcoming, s.index + 1);
      select(
        s.index,
        false,
        s.at,
        valid(s.decision, s.index),
        s.listened,
        s.counted,
      );
      if (pinned.get()) refill();
      else if (wave.get() && !queue.get()[index.get() + 1]) refill();
      else checkUpcoming();
    }
  } catch {
    localStorage.removeItem("sideb");
  }
}
let playRequested = false;
function play() {
  playRequested = true;
  if (!audio.readyState && current()?.origin) fetchingTrack.set(true);
  audio.play().catch((e) => {
    if (e.name === "NotAllowedError") {
      fetchingTrack.set(false);
      message.set("Нажмите кнопку воспроизведения");
    }
  });
}
function select(
  i: number,
  start = true,
  at = 0,
  selected?: Decision,
  elapsed = 0,
  alreadyCounted = false,
) {
  cancelIntent();
  const q = queue.get();
  const track = playableById.get().get(q[i]);
  if (!track) return;
  activeTrial = undefined;
  decision = selected;
  listening.reset(at, elapsed, alreadyCounted);
  if (wave.get() === "Незнакомое") discovered.add(identity(track));
  const overlap = audio.load(
    audioUrl(track),
    at,
    canStreamPCM(track) ? track.duration : undefined,
    !!track.origin,
  );
  if (overlap > 0) {
    at = overlap;
    listening.reset(at, overlap, alreadyCounted);
  }
  index.set(i);
  fallback = false;
  position.set(at);
  fetchingTrack.set(!!track.origin && start);
  playRequested = start;

  showMedia(track);
  mesh.refreshNetwork();
  save();
  if (start) play();
}
export function move(step: number) {
  const t = current();
  if (step === 1 && listening.started && t) {
    const quick = listening.quickSkip(t.duration);
    const key = identity(t);
    if (quick) observeTrial("skip");
    record({
      kind: quick ? "skip" : "next",
      track: key,
      seconds: listening.seconds,
      mode: wave.get(),
    });
    skips = wave.get() && quick ? skips + 1 : 0;
    if (skips) {
      skipped.delete(key);
      skipped.add(key);
      if (skipped.size > 5) skipped.delete(skipped.values().next().value!);
    }
    if (
      skips >= 2 &&
      wave.get() === "Для меня" &&
      !focusTrack.get() &&
      mood.get() == null
    ) {
      refill(true);
      skips = 0;
    }
  }
  advance(step);
}
function advance(step: number, resume = true) {
  // A fast skip may overtake the worker. Never advance to a stale or hidden pick.
  if (step > 0 && planner.pending && wave.get()) refill(false, true);
  const q = queue.get();
  for (let i = index.get() + step; i >= 0 && i < q.length; i += step) {
    if (playableById.get().has(q[i])) {
      const selected =
        step === 1 && i === index.get() + 1 && upcoming?.id === q[i]
          ? upcoming
          : undefined;
      upcoming = undefined;
      if (wave.get()) pinned.set(Math.max(0, pinned.get() + index.get() - i));
      if (wave.get() && i > 49) {
        queue.set(q.slice(i - 49));
        select(49, resume, 0, selected);
      } else select(i, resume, 0, selected);
      if (step > 0 && wave.get()) refill();

      return;
    }
  }
  if (step > 0) {
    if (wave.get()) {
      message.set(
        wave.get() === "Незнакомое"
          ? "Незнакомые треки закончились"
          : wave.get() === "Давно не слушал"
            ? "Забытые треки закончились"
            : "В волне больше нет доступных записей",
      );
      decision = upcoming = undefined;
      pinned.set(0);
      planner.cancel();
      wave.set(null);
      mesh.stop();
    }
    audio.pause();
    seek(0, false);
  }
}
export function seek(t: number, manual = true) {
  if (manual) scratch(t - position.get(), volume.get());
  listening.seek(t);
  audio.currentTime = t;
  position.set(t);
  save();
}
export function pauseForConnect() {
  audio.pause();
  position.set(audio.currentTime);
  save();
}
function registerRemote(tracks: Track[]) {
  const additions = tracks.filter((t) => t.meshVersion).map(fromMesh);
  if (additions.length) keepRemote(additions, true);
}
function keepRemote(additions: Track[], replace: boolean) {
  const keep = new Set(queue.get());
  const byID = new Map(
    remoteTracks
      .get()
      .filter((t) => keep.has(t.id))
      .map((t) => [t.id, t]),
  );
  for (const t of additions) if (replace || !byID.has(t.id)) byID.set(t.id, t);
  remoteTracks.set([...byID.values()]);
}
export function playCommunity(hit: Track) {
  start([fromMesh(hit)]);
}

export function start(tracks: Track[], i = 0, at = 0, shuffleQueue = false) {
  if (!tracks.length) return;
  shuffled = shuffleQueue;
  registerRemote(tracks);
  decision = upcoming = undefined;
  pinned.set(0);
  planner.cancel();
  wave.set(null);
  focusTrack.set(undefined);
  mood.set(undefined);
  excluded.set(new Set());
  skipped.clear();
  reasons.set({});
  discovered.clear();
  failed.clear();
  skips = 0;
  queue.set(tracks.map((t) => t.id));
  select(i, true, at);
}
export function shuffle(tracks = library.get()) {
  const unique = new Map<string, Track>();
  for (const t of tracks) unique.set(t.recording || t.id, t);
  const a = [...unique.values()];
  for (let i = a.length - 1; i > 0; i--) {
    const j = Math.floor(Math.random() * (i + 1));
    [a[i], a[j]] = [a[j], a[i]];
  }
  start(a, 0, 0, true);
}
export function toggle() {
  if (!audio.src) shuffle();
  else if (audio.paused) play();
  else audio.pause();
}
audio.addEventListener("loadedmetadata", () => {
  const t = current();
  if (
    t?.origin &&
    audio.src.includes(
      "/api/siftmesh/audio/" + t.id + "/" + t.meshVersion + "/",
    ) &&
    Number.isFinite(audio.duration)
  ) {
    remoteTracks.set(
      remoteTracks
        .get()
        .map((x) => (x.id === t.id ? { ...x, duration: audio.duration } : x)),
    );
  }
});
audio.addEventListener("playing", () => {
  fetchingTrack.set(false);
  const t = current();
  if (t && !listening.started && decision && wave.get()) {
    activeTrial = { id: identity(t), fresh: decision.context[5] === 1 };
    waveStats.set([...waveStats.get().slice(-99), activeTrial]);
  }
  if (t && !listening.started)
    record({
      kind: "start",
      track: identity(t),
      mode: wave.get(),
      context: decision?.context,
    });
  listening.started = true;
  playing.set(true);
});
audio.addEventListener("pause", () => {
  playing.set(false);
  if (audio.paused) fetchingTrack.set(false);
  save();
});
let warming: string | undefined;
let intent: number | undefined;
function cancelIntent() {
  window.clearTimeout(intent);
}
export function warmTrack(t?: Track) {
  cancelIntent();
  if (!t || t.origin || canStreamPCM(t) || playback(false) !== "audio") return;
  const url = audioUrl(t);
  if (
    url !== audio.src &&
    (audio.paused || audio.duration - audio.currentTime > 12)
  ) {
    audio.warm(url, "metadata");
  }
}
export function playIntent(t: Track) {
  const prepare = () => {
    cancelIntent();
    intent = window.setTimeout(() => warmTrack(t), 150);
  };
  return {
    onMouseEnter: prepare,
    onMouseLeave: cancelIntent,
    onFocus: prepare,
    onBlur: cancelIntent,
  };
}
queue.listen((q, previous) => {
  audio.cancelWarm("auto");
  const i = index.get() + 1;
  if (q[i] !== previous?.[i]) audio.invalidate();
});
quality.listen(() => audio.invalidate());
sleep.listen(() => audio.invalidate());
wave.listen(() => audio.invalidate());
quality.listen(() => audio.cancelWarm());
sleep.listen(() => audio.cancelWarm());
function stopAtBoundary(t: Track | undefined, next: Track | undefined) {
  const timer = sleep.get();
  if (typeof timer === "number") return timer <= Date.now();
  return (
    timer === "track" ||
    (timer === "album" &&
      (!t ||
        !next ||
        (!t.release && !t.album) ||
        albumKey(t) !== albumKey(next)))
  );
}
audio.addEventListener("timeupdate", () => {
  // Only warm the committed next pick, close to the end of real playback.
  const remaining = audio.duration - audio.currentTime;
  if (
    listening.started &&
    !audio.paused &&
    !audio.seeking &&
    remaining > 0 &&
    remaining < 24
  ) {
    const id = queue.get()[index.get() + 1];
    const nextLocal = playableById.get().get(id);
    const t = current();
    if (t && nextLocal && !nextLocal.origin && !stopAtBoundary(t, nextLocal)) {
      const q = quality.get();
      const transition = wave.get()
        ? q.crossfade > 0
        : !shuffled &&
          q.gapless &&
          !!(t.album || t.release) &&
          albumKey(t) === albumKey(nextLocal);
      if (
        transition &&
        !fallback &&
        audio.src === audioUrl(t) &&
        canStreamPCM(nextLocal)
      ) {
        audio.schedule(
          audioUrl(nextLocal),
          nextLocal.duration,
          wave.get() ? q.crossfade : 0,
        );
      } else if (
        remaining < 12 &&
        playback(false) === "audio" &&
        !canStreamPCM(nextLocal)
      ) {
        audio.warm(audioUrl(nextLocal), "auto");
      }
    }
  }
  const next = upcoming;
  if (
    !audio.paused &&
    !audio.seeking &&
    remaining > 0 &&
    remaining < 30 &&
    next &&
    next.id !== warming &&
    wave.get() &&
    networkEnabled.get()
  ) {
    const item = remoteTracks.get().find((t) => t.id === next.id);
    if (item && !stopAtBoundary(current(), item)) {
      warming = item.id;
      void fetch(audioUrl(item), { method: "HEAD" }).catch(() => {});
    }
  }
  const t = current();
  if (t && listening.advance(audio.currentTime, t.duration, audio.seeking)) {
    record({
      kind: "heard",
      item: rememberDates.get() ? entry(t) : undefined,
      track: identity(t),
      seconds: listening.seconds,
      mode: wave.get(),
    });
    mark(t, {
      heard: true,
      ...(rememberDates.get() ? { lastHeard: Date.now() } : {}),
    });
  }
  position.set(audio.currentTime);
  if (Date.now() - lastSave > 3000) {
    save();
    lastSave = Date.now();
  }
});
audio.addEventListener("seeked", () => {
  listening.seek(audio.currentTime);
});
audio.addEventListener("ended", () => {
  const t = current();
  if (t && listening.finished(t.duration)) {
    const context = t.duration > 0 ? learn("finish") : undefined;
    skipped.delete(identity(t));
    observeTrial("finish");
    const prev = taste.get()[identity(t)],
      year = new Date().getFullYear();
    record({
      kind: "finish",
      item: rememberDates.get() ? entry(t) : undefined,
      track: identity(t),
      seconds: listening.seconds,
      year,
      mode: wave.get(),
      ...context,
    });
    mark(t, {
      heard: true,
      ...(!listening.counted && rememberDates.get()
        ? { lastHeard: Date.now() }
        : {}),
      plays: (prev?.plays || 0) + 1,
      year,
      yearly: 1 + (prev?.year === year ? prev.yearly || 0 : 0),
    });
  }
  skips = 0;
  const available = sleep.get() === "album" ? playableById.get() : undefined;
  let i = index.get() + 1;
  const q = queue.get();
  while (available && i < q.length && !available.has(q[i])) i++;
  const stop = stopAtBoundary(t, available?.get(q[i]));
  if (stop) {
    setSleep(null);
    playing.set(false);
  }
  advance(1, !stop);
});
audio.addEventListener("error", () => {
  const track = current();
  if (!track || !playRequested) return;
  if (
    !fallback &&
    (!track.origin || audio.error?.code === 3 || audio.error?.code === 4)
  ) {
    fallback = true;
    audio.load(
      audioUrl(track, "mp3"),
      position.get(),
      undefined,
      !!track.origin,
    );
    play();
    return;
  }
  fetchingTrack.set(false);
  if (track.origin) {
    mesh.stop();
    networkState.set("Трек из сети недоступен");
  }
  message.set(
    track.origin
      ? "Трек из сети недоступен. Продолжаем локально"
      : "Не удалось воспроизвести файл",
  );
  playing.set(false);
  failed.add(queue.get()[index.get()]);
  if (wave.get()) refill();
  advance(1);
});
