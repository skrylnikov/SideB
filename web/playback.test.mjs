import { test } from "node:test";
import assert from "node:assert/strict";
import { WavePlanner } from "./src/wavePlanner.ts";
import { ListeningProgress } from "./src/listeningProgress.ts";

test("listening ignores seeks, paused restoration and duplicate heard events", () => {
  const progress = new ListeningProgress();
  progress.reset(1.5);
  assert.equal(progress.advance(2, 4, false), false);
  assert.equal(progress.seconds, 0);
  progress.started = true;
  assert.equal(progress.advance(3, 4, false), false);
  assert.equal(progress.quickSkip(4), true);
  assert.equal(progress.advance(3.5, 4, true), false);
  progress.seek(0);
  assert.equal(progress.advance(1, 4, false), true);
  assert.equal(progress.quickSkip(4), false);
  assert.equal(progress.finished(4), false);
  progress.reset(1, progress.seconds, progress.counted);
  progress.started = true;
  assert.equal(progress.advance(2, 4, false), false);
  assert.equal(progress.finished(4), true);
});

test("only the latest pending wave runs and cancellation suppresses late replies", (t) => {
  const posts = [];
  const original = globalThis.Worker;
  let worker;
  t.after(() => {
    if (original) globalThis.Worker = original;
    else delete globalThis.Worker;
  });
  globalThis.Worker = class {
    constructor() {
      worker = this;
    }
    postMessage(job) {
      posts.push(job);
    }
    terminate() {}
    reply(picks) {
      this.onmessage({ data: { picks } });
    }
  };
  const tracks = [{ id: "a" }, { id: "b" }];
  const planner = new WavePlanner();
  const results = [];
  const run = (mode, sound) =>
    planner.schedule(
      tracks,
      {
        mode,
        recent: [],
        profile: {},
        failed: new Set(),
        options: { sound },
      },
      (picks) => results.push(picks),
    );
  run("Для меня", { ids: [], rankings: {} });
  run("Бодрее");
  run("Спокойнее");
  assert.equal(posts.length, 1);
  assert.ok(posts[0].module instanceof WebAssembly.Module);
  worker.reply(["old"]);
  assert.equal(posts.length, 2);
  assert.equal(posts[1].plan.mode, "Спокойнее");
  assert.equal(posts[1].module, undefined);
  assert.equal(posts[1].tracks, undefined);
  assert.equal(posts[1].sound, null);
  worker.reply(["new"]);
  assert.equal(planner.pending, false);
  run("Для меня");
  planner.cancel();
  worker.reply(["cancelled"]);
  assert.deepEqual(results, [["new"]]);
  run("Для меня");
  worker.onerror();
  assert.equal(results[1].length, 2);
  assert.equal(planner.pending, false);
  run("Для меня");
  assert.equal(posts.at(-1).module, posts[0].module);
  assert.equal(posts.at(-1).tracks, tracks);
});
