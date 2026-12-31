import { atom } from "nanostores";
import { initial, restoreModel, type Model } from "./bandit";
import type { Profile } from "./wave";

export const contexts = atom<Record<string, Model>>({}),
  lessArtists = atom<Record<string, string>>({});
type State = {
  contexts?: Record<string, Model>;
  lessArtists?: Record<string, string>;
  taste: Profile;
  albums: string[];
  dates: boolean;
  model: Model;
};
export const taste = atom<Profile>({}),
  favorites = atom<string[]>([]),
  rememberDates = atom(true),
  learner = atom(initial());
export const syncError = atom(false);
const prefix = "sideb.pending.";
const legacy = [
  "sideb.taste",
  "sideb.albums",
  "sideb.dates",
  "sideb.linucb.v1",
];
let version = -1,
  active: Promise<void> | undefined,
  serial = 0;
type Action = {
  item?: import("./collection").Entry;
  kind: string;
  track?: string;
  value?: boolean;
  year?: number;
  from?: string;
  seconds?: number;
  context?: number[];
  mode?: string | null;
  situation?: string;
  until?: number;
};
function enqueue(action: Action) {
  const random = crypto.getRandomValues(new Uint32Array(4)).join("-");
  const order = Date.now() + "-" + String(++serial).padStart(10, "0");
  localStorage.setItem(
    prefix + order + "-" + random,
    JSON.stringify({
      id: random,
      at: rememberDates.get() ? Date.now() : undefined,
      ...action,
    }),
  );
}
export function record(action: Action) {
  enqueue(action);
  void syncListener();
}
function pending() {
  return Object.keys(localStorage)
    .filter((k) => k.startsWith(prefix))
    .sort()
    .slice(0, 50);
}
async function post(events: unknown[]) {
  const body = JSON.stringify(events);
  const r = await fetch("/api/listener", {
    method: "POST",
    headers: { "Content-Type": "application/json", "x-sideb": "1" },
    body,
    keepalive: body.length < 16000,
  });
  if (!r.ok) throw Error("listener");
}
async function migrate() {
  if (!legacy.some((k) => localStorage.getItem(k) !== null)) return;
  const id =
    localStorage.getItem("sideb.import") ||
    "import-" + crypto.getRandomValues(new Uint32Array(4)).join("-");
  localStorage.setItem("sideb.import", id);
  const state: State = {
    taste: JSON.parse(localStorage.getItem(legacy[0]) || "{}"),
    albums: JSON.parse(localStorage.getItem(legacy[1]) || "[]"),
    dates: localStorage.getItem(legacy[2]) !== "off",
    model: restoreModel(localStorage.getItem(legacy[3])),
  };
  await post([{ kind: "import", id, legacy: state }]);
  for (const k of [...legacy, "sideb.import"]) localStorage.removeItem(k);
}
async function flush() {
  if (version < 0) await migrate();
  for (;;) {
    const keys = pending();
    if (keys.length) {
      const batch = keys.flatMap((k) => {
        const s = localStorage.getItem(k);
        return s ? [JSON.parse(s)] : [];
      });
      if (batch.length) await post(batch);
      for (const k of keys) localStorage.removeItem(k);
      continue;
    }
    const r = await fetch("/api/listener?version=" + version, {
      cache: "no-store",
    });
    if (!r.ok) throw Error("listener");
    const data = await r.json();
    if (pending().length) continue;
    if (data.profile) {
      const p: State = data.profile;
      taste.set(p.taste);
      favorites.set(p.albums);
      rememberDates.set(p.dates);
      learner.set(p.model);
      contexts.set(p.contexts ?? {});
      lessArtists.set(p.lessArtists ?? {});
      version = data.version;
    }
    syncError.set(false);
    return;
  }
}
export function syncListener() {
  if (!active)
    active = flush()
      .catch(() => {
        syncError.set(true);
      })
      .finally(() => {
        active = undefined;
      });
  return active;
}
