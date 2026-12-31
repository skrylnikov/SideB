// Feed gzipped, pseudonymized events and sound features on stdin. No profile writes.
import { readFileSync } from "node:fs";
import { gunzipSync } from "node:zlib";
import { engine } from "../web/src/engine.ts";
import { pathToFileURL } from "node:url";
import { resolve } from "node:path";
import assert from "node:assert/strict";

const baseline = await import(
  pathToFileURL(resolve(process.argv[2] ?? "target/wave-baseline/engine.ts"))
);
const { tracks, events, sound } = JSON.parse(gunzipSync(readFileSync(0)));
const key = (t) => t.recording || t.id;
const lookup = new Map();
for (const t of tracks) {
  lookup.set(t.id, t);
  if (!lookup.has(key(t))) lookup.set(key(t), t);
}
const profile = { taste: {}, model: engine(1, {}) };
let oldModel = baseline.engine(1, {});
const skipped = new Set();
const runs = [];
let recent = [],
  last = -Infinity,
  streak = 0,
  active,
  sessions = 0;
const trials = 5;
const sessionGap = 30 * 60 * 1000;
const indexed = new Set(sound.ids);
const unknown = tracks.filter((t) => t.added == null).length;
const catalog = tracks.filter((t) => indexed.has(t.id));
let previous = 0;
for (const e of events) {
  assert(e.at >= previous);
  previous = e.at;
  const t = lookup.get(e.key);
  const k = t ? key(t) : e.key;
  if (e.kind === "start") {
    if (e.at - last > sessionGap) {
      recent = [];
      skipped.clear();
      streak = 0;
      sessions++;
    }
    // A missing outcome breaks a run of consecutive skips.
    if (active?.outcome !== "skip") streak = 0;
    active = undefined;
    if (t) {
      const pool = tracks.filter((c) => c.added == null || c.added <= e.at);
      const seeds = new Set(recent.slice(-2).map((v) => v.id));
      for (const c of pool) {
        const p = profile.taste[key(c)];
        if (p?.liked || p?.plays >= 2) seeds.add(c.id);
      }
      const change = streak >= 2;
      if (change) streak = 0;
      const request = {
        tracks: pool,
        recent: recent.slice(-30),
        now: e.at,
        seed: runs.length + 1,
        limit: 20,
        change,
        sound: recent.length
          ? {
              ids: sound.ids,
              rankings: Object.fromEntries(
                Object.entries(sound.rankings).map(([m, rows]) => [
                  m,
                  rows.map((r, i) => (seeds.has(sound.ids[i]) ? r : [])),
                ]),
              ),
            }
          : sound,
      };
      const eligible =
        pool.some((c) => key(c) === k) &&
        !request.recent.some((c) => key(c) === k);
      function rank(fn, trial) {
        if (!eligible) return 0;
        const picks = fn(0, {
          ...request,
          profile: fn === engine ? profile : { ...profile, model: oldModel },
          skipped: fn === engine ? [...skipped] : [],
          seed: request.seed + trial * 100003,
        });
        const ids = picks.map((p) => key(pool[p.index]));
        assert.equal(new Set(ids).size, ids.length);
        return ids.indexOf(k) + 1;
      }
      active = {
        k,
        eligible,
        change,
        wave: !!e.context,

        trained:
          Object.values(profile.taste).filter((p) => p.liked || p.plays >= 2)
            .length >= 2,
        old: Array.from({ length: trials }, (_, i) => rank(baseline.engine, i)),
        current: Array.from({ length: trials }, (_, i) => rank(engine, i)),
      };
      runs.push(active);
      recent.push(t);
    }
    last = e.at;
    continue;
  }
  if (e.context) {
    const feedback = { context: e.context, kind: e.kind, value: e.value };
    oldModel = baseline.engine(3, { model: oldModel, ...feedback });
    const updated = engine(3, { model: profile.model, ...feedback });
    if (e.kind === "skip") {
      // Compare after the same JSON round trip to avoid floating-point noise.
      const neutral = engine(3, {
        model: profile.model,
        context: e.context,
        kind: "next",
      });
      assert.equal(updated.count, profile.model.count);
      assert.deepEqual(updated, neutral);
    } else profile.model = updated;
  }
  if (!k) continue;
  if (e.kind === "finish" || (e.kind === "like" && e.value)) skipped.delete(k);
  const p = (profile.taste[k] ??= {});
  if (e.kind === "like") {
    p.liked = e.value;
    p.hidden = false;
  }
  if (e.kind === "hide") {
    p.hidden = e.value;
    p.liked = false;
  }
  if (e.kind === "heard" || e.kind === "finish") {
    p.heard = true;
    p.lastHeard = e.at;
  }
  if (e.kind === "finish") p.plays = (p.plays ?? 0) + 1;
  if (active && active.k === k) {
    if (e.kind === "like" && e.value) active.like = true;
    if (["finish", "skip", "next"].includes(e.kind)) active.outcome = e.kind;
    if (e.kind === "skip") {
      streak++;
      skipped.delete(k);
      skipped.add(k);
      if (skipped.size > 5) skipped.delete(skipped.values().next().value);
    } else if (["finish", "next", "heard"].includes(e.kind)) streak = 0;
  }
}
function tally(rows) {
  function hits(version) {
    return Array.from(
      { length: trials },
      (_, i) => rows.filter((r) => r[version][i] > 0).length,
    );
  }
  return {
    n: rows.length,
    eligible: rows.filter((r) => r.eligible).length,
    old20: hits("old"),
    new20: hits("current"),
  };
}
const positive = (r) => r.like || r.outcome === "finish";
const skip = (r) => r.outcome === "skip" && !positive(r);
console.log(
  JSON.stringify({
    catalog: tracks.length,
    indexed: catalog.length,
    unknownAdded: unknown,
    sessions,
    oldUpdates: oldModel.count,
    newUpdates: profile.model.count,
    skipsWithContext: events.filter((e) => e.kind === "skip" && e.context)
      .length,
    starts: events.filter((e) => e.kind === "start").length,
    all: tally(runs),
    trained: tally(runs.filter((r) => r.trained)),
    suggested: tally(runs.filter((r) => r.wave)),
    withoutContext: tally(runs.filter((r) => !r.wave)),
    positive: tally(runs.filter(positive)),
    suggestedPositive: tally(runs.filter((r) => r.wave && positive(r))),
    noContextPositive: tally(runs.filter((r) => !r.wave && positive(r))),
    skip: tally(runs.filter(skip)),
    suggestedSkip: tally(runs.filter((r) => r.wave && skip(r))),
    noContextSkip: tally(runs.filter((r) => !r.wave && skip(r))),
    switch: tally(runs.filter((r) => r.change)),
    switchPositive: tally(runs.filter((r) => r.change && positive(r))),
  }),
);
