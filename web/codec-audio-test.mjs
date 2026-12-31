// Offline DSP regression. Use a blank JS runtime for Web Audio, no device playback.
import { readFile } from "node:fs/promises";
import assert from "node:assert/strict";
import { chromium, firefox, webkit } from "playwright";
const root = process.argv[2] || "data/codec-lab-30";
const html = await readFile(root + "/index.html", "utf8");
const report = JSON.parse(html.match(/id="report">([\s\S]*?)<\/script>/)[1]);
const extract = (start, end) => {
  const i = html.indexOf(start),
    j = html.indexOf(end, i);
  assert(i >= 0 && j > i);
  return html.slice(i, j);
};
const dsp =
  extract("function clip(", "function load(") +
  extract("function start()", "function mark()") +
  extract("async function listen(", "buttons.forEach((b, i) => (b.onclick");
for (const engine of [chromium, webkit, firefox]) {
  const browser = await engine.launch();
  try {
    const runtime = await browser.newPage();
    for (let i = 0; i < report.tracks.length; i++) {
      const inputs = await Promise.all(
        ["Opus64", "Opus128", "FLAC"].map(async (n) => {
          const file = await readFile(root + "/" + i + "-" + n + ".js", "utf8");
          return JSON.parse("[" + file.slice(5, -1) + "]");
        }),
      );
      const result = await runtime.evaluate(
        async ({ dsp, inputs, rate, seconds }) => {
          const cache = new Map(),
            report = { rate, seconds },
            $ = () => ({}),
            mark = () => {};
          let ctx = new OfflineAudioContext(2, rate, rate),
            files,
            voices,
            started,
            selected,
            playing,
            mapping,
            position = seconds - 1,
            version = 0,
            ready = true,
            finished = false;
          const { clip, listen } = eval(
            "(()=>{" + dsp + ";return {clip,listen}})()",
          );
          for (const input of inputs) await clip(...input);
          const decoded = await Promise.all(cache.values());
          let count = 0,
            maxError = 0,
            minSeparation = Infinity;
          for (const [a, b] of [
            [0, 1],
            [0, 2],
            [1, 2],
          ]) {
            files = decoded.filter((_, j) => j === a || j === b);
            for (const order of [0, 1])
              for (const x of [0, 1]) {
                mapping = [order, 1 - order, x];
                // Engines without suspend render each selection from the same start.
                const liveSwitch =
                  typeof OfflineAudioContext.prototype.suspend === "function";
                for (const index of liveSwitch ? [0] : [0, 1, 2]) {
                  playing = false;
                  const offline = new OfflineAudioContext(2, rate, rate);
                  // Simulate the real-time context's resume while scheduling exact switches.
                  ctx = {
                    get currentTime() {
                      return offline.currentTime;
                    },
                    destination: offline.destination,
                    createBufferSource: () => offline.createBufferSource(),
                    createGain: () => offline.createGain(),
                    resume: async () => {},
                  };
                  await listen(index);
                  const switches = (liveSwitch ? [0.25, 0.5, 0.75] : []).map(
                    (time, k) =>
                      offline.suspend(time).then(async () => {
                        await listen([1, 2, 0][k]);
                        await offline.resume();
                      }),
                  );
                  const out = await offline.startRendering();
                  await Promise.all(switches);
                  const level = Math.min(
                    ...files.map((f) => (0.8 * f.rms) / f.peak),
                  );
                  for (const [k, id] of (liveSwitch
                    ? [order, 1 - order, x, order]
                    : [mapping[index]]
                  ).entries()) {
                    let error = 0,
                      other = 0,
                      energy = 0;
                    for (let ch = 0; ch < 2; ch++) {
                      const actual = out.getChannelData(ch);
                      const expected = files.map((f) =>
                        f.buf.getChannelData(ch),
                      );
                      for (
                        let j = (k * rate) / 4 + rate * 0.05;
                        j < ((k + 1) * rate) / 4 - rate * 0.01;
                        j++
                      ) {
                        const t =
                          position * rate + j - Math.round(0.015 * rate);
                        error +=
                          (actual[j] -
                            (expected[id][t] * level) / files[id].rms) **
                          2;
                        other +=
                          (actual[j] -
                            (expected[1 - id][t] * level) /
                              files[1 - id].rms) **
                          2;
                        energy += actual[j] ** 2;
                      }
                    }
                    if (!(
                      energy > 0 &&
                      error / energy < 1e-8 &&
                      other / energy > 1e-6
                    ))
                      throw Error(
                        JSON.stringify({
                          a,
                          b,
                          order,
                          x,
                          k,
                          error,
                          other,
                          energy,
                        }),
                      );
                    maxError = Math.max(maxError, Math.sqrt(error / energy));
                    minSeparation = Math.min(
                      minSeparation,
                      Math.sqrt(other / energy),
                    );
                    count++;
                  }
                }
              }
          }
          return { count, maxError, minSeparation };
        },
        { dsp, inputs, rate: report.rate, seconds: report.seconds },
      );
      console.log(engine.name(), i, result);
    }
  } finally {
    await browser.close();
  }
}
