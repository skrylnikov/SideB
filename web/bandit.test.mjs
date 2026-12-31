import { test } from "node:test";
import assert from "node:assert/strict";
import {
  initial,
  observe,
  score,
  quickSkip,
  thresholds,
  restoreModel,
} from "./src/bandit.ts";
import { engine } from "./src/engine.ts";
import { recommendNext } from "./src/wave.ts";
const clap = [1, 0, 0, 0, 0, 0, 1],
  dsp = [0, 1, 0, 0, 0, 0, 1];
test("prior and uncertainty bonus, separate from predicted reward", () => {
  const m = initial();
  assert.deepEqual(m.weights, [0.25, 0.2, 0.2, 0.15, 0.1, 0.1, 0]);
  assert.ok(score(m, clap) > score(m, dsp));
  const repeat = engine(3, { model: m, context: clap, reward: 0.25 });
  assert.deepEqual(repeat.weights, m.weights);
  assert.ok(score(repeat, clap) < score(m, clap));
  assert.equal(repeat.count, 1);
  assert.deepEqual(restoreModel(JSON.stringify(repeat)), repeat);
  assert.deepEqual(restoreModel("broken"), m);
  assert.deepEqual(restoreModel('{"weights":[]}'), m);
});
test("feedback reverses initial preference between similar tracks", () => {
  const tracks = ["a", "b", "c"].map((id) => ({ id }));
  const sound = {
    ids: ["a", "b", "c"],
    rankings: { "CLAP Music": [[1]], DSP: [[2]] },
  };
  let model = initial();
  const next = () =>
    recommendNext(tracks, "Для меня", {}, [tracks[0]], new Set(), false, {
      model,
      sound,
    });
  const first = next();
  assert.equal(first.track.id, "b");
  for (let i = 0; i < 12; i++) {
    model = observe(model, first.context, "hide");
    model = observe(model, [...dsp.slice(0, 5), 1, 1], "like");
  }
  assert.equal(next().track.id, "c");
  assert.equal(
    recommendNext(
      tracks,
      "Для меня",
      { c: { hidden: true } },
      [tracks[0]],
      new Set(),
      false,
      { model, sound },
    ).track.id,
    "b",
  );
});
test("shared listening thresholds use seconds and adjust for short tracks", () => {
  assert.deepEqual(thresholds(100), { skip: 20, heard: 30, finish: 70 });
  assert.deepEqual(thresholds(10), { skip: 5, heard: 5, finish: 7 });
  assert.deepEqual(thresholds(NaN), { skip: 0, heard: 0, finish: 1 });
});
test("quick skips affect the session only, even with a legacy reward", () => {
  assert.equal(quickSkip(19, 180), true);
  assert.equal(quickSkip(20, 180), false);
  assert.equal(quickSkip(6, 12), false);
  assert.equal(quickSkip(0, 0), false);
  const model = observe(initial(), clap, "finish");
  assert.equal(model.count, 1);
  assert.deepEqual(
    engine(3, { model, context: clap, kind: "skip", reward: -0.45 }),
    model,
  );
});
