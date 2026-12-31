import { test } from "node:test";
import assert from "node:assert/strict";
import { parseLyrics } from "./src/lyrics.ts";
test("LRC sorts repeated timestamps, applies millisecond offset and keeps blank pauses", () => {
  assert.deepEqual(
    parseLyrics(
      "[ar:Demo]\n[offset:+250]\n[00:04][01:00.500] One\r\n[00:05.25]\n[00:66]Bad",
    ),
    [
      { at: 3.75, words: "One" },
      { at: 5, words: "" },
      { at: 60.25, words: "One" },
    ],
  );
  assert.deepEqual(parseLyrics("no timestamps"), []);
});
