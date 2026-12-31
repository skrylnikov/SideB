// Playwright installs this in every frame, including the independent codec lab.
export function silentAudio() {
  const muted = Object.getOwnPropertyDescriptor(
    HTMLMediaElement.prototype,
    "muted",
  );
  Object.defineProperty(HTMLMediaElement.prototype, "muted", {
    ...muted,
    set() {
      muted.set.call(this, true);
    },
  });
  const play = HTMLMediaElement.prototype.play;
  HTMLMediaElement.prototype.play = function () {
    this.muted = true;
    return play.call(this);
  };
  window.AudioContext = class extends AudioContext {
    constructor(...args) {
      super(...args);
      const sink = this.createGain();
      sink.gain.value = 0;
      // Keep worklets running for timing checks without connecting the test mix to speakers.
      sink.connect(this.createMediaStreamDestination());
      Object.defineProperty(this, "destination", { value: sink });
    }
  };
}

// Check the actual document before starting a codec comparison.
export async function assertSilent(root) {
  await root.locator("body").evaluate(async () => {
    const ctx = new AudioContext();
    const media = new Audio();
    media.muted = false;
    const silent =
      media.muted &&
      ctx.destination instanceof GainNode &&
      ctx.destination.gain.value === 0;
    await ctx.close();
    if (!silent) throw Error("Test audio output is not muted");
  });
}
