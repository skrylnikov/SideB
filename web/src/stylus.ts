import { atom } from "nanostores";

export const effects = atom(localStorage.getItem("sideb.stylus") !== "off");
export const rotation = atom(0);
export const scratching = atom(false);
let tail: number | undefined;
let context: AudioContext | undefined;
let gain: GainNode | undefined;
let noise: AudioBuffer | undefined;
let last = -Infinity;
let active: GainNode | undefined;
let direction = 0;

export function setLevel(volume: number) {
  if (gain) gain.gain.value = effects.get() ? volume / 100 : 0;
}
export function toggleEffects(volume: number) {
  effects.set(!effects.get());
  localStorage.setItem("sideb.stylus", effects.get() ? "on" : "off");
  setLevel(volume);
}
// Short, pitch-swept bursts of filtered surface noise. Never route the media
// element through Web Audio: a suspended context must not silence playback.
export function prepareScratch() {
  if (!effects.get() || !window.AudioContext) return;
  try {
    const ctx = (context ??= new AudioContext());
    if (ctx.state !== "running") void ctx.resume().catch(() => {});
    return ctx;
  } catch {
    return;
  }
}
function friction(delta: number, volume: number) {
  if (!effects.get() || !volume || !window.AudioContext) return;
  const ctx = prepareScratch();
  if (!ctx) return;
  if (!gain || !noise) {
    gain = ctx.createGain();
    gain.connect(ctx.destination);
    setLevel(volume);
    noise = ctx.createBuffer(
      1,
      Math.ceil(ctx.sampleRate * 0.32),
      ctx.sampleRate,
    );
    const data = noise.getChannelData(0);
    for (let i = 0; i < data.length; i++)
      data[i] =
        (Math.random() * 2 - 1) *
        (0.65 + 0.35 * Math.cos((i * 290) / ctx.sampleRate));
  }
  const now = ctx.currentTime;
  const forward = delta > 0;
  if (now - last < 0.035 && Math.sign(delta) === direction) return;
  direction = Math.sign(delta);
  last = now;
  // Crossfade successive strokes so rapid scrubbing cannot stack full-volume bursts.
  if (active) {
    active.gain.cancelScheduledValues(now);
    active.gain.setTargetAtTime(0, now, 0.004);
  }
  const speed = Math.min(1, Math.sqrt(Math.abs(delta) / 5));
  const duration = 0.16 + speed * 0.12;
  const source = ctx.createBufferSource(),
    filter = ctx.createBiquadFilter(),
    env = ctx.createGain();
  source.buffer = noise;
  filter.type = "bandpass";
  filter.Q.value = 1.1;
  const peak = 1300 + speed * 1400;
  const sweep = (param: AudioParam, scale: number) => {
    param.setValueAtTime((forward ? 430 : peak) * scale, now);
    param.exponentialRampToValueAtTime(
      (forward ? peak : 450) * scale,
      now + duration * 0.58,
    );
    param.exponentialRampToValueAtTime(
      (forward ? 850 : 240) * scale,
      now + duration,
    );
  };
  sweep(filter.frequency, 1);
  // A low, rough harmonic layer follows the friction sweep.
  const rasp = ctx.createOscillator(),
    mix = ctx.createGain();
  rasp.type = "sawtooth";
  sweep(rasp.frequency, 0.22);
  mix.gain.value = 0.15;
  rasp.connect(mix).connect(env);
  source.connect(filter).connect(env);
  const stroke = ctx.createGain();
  active = stroke;
  env.gain.setValueAtTime(0, now);
  env.gain.linearRampToValueAtTime(0.9, now + 0.009);
  env.gain.linearRampToValueAtTime(0.76, now + duration * 0.55);
  env.gain.linearRampToValueAtTime(0, now + duration);
  env.connect(stroke).connect(gain);
  for (const node of [source, rasp]) {
    node.start(now);
    node.stop(now + duration);
  }
}
export function scratch(delta: number, volume: number) {
  if (!delta || !Number.isFinite(delta)) return;
  scratching.set(true);
  rotation.set(
    rotation.get() + Math.sign(delta) * Math.min(900, Math.abs(delta) * 36),
  );
  clearTimeout(tail);
  tail = window.setTimeout(() => scratching.set(false), 260);
  try {
    friction(delta, volume);
  } catch {
    /* Playback and seeking still work without Web Audio. */
  }
}
