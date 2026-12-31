import { atom } from "nanostores";
const key = "sideb.quality.v3";
export const defaults = {
  library: 160,
  economy: false,
  stream: 64,
  weak: 48,
  play: "auto",
  original: false,
  upgrade: true,
  fast: true,
  gapless: false,
  crossfade: 0,
};
function read() {
  try {
    return {
      ...defaults,
      ...JSON.parse(localStorage.getItem(key) || "{}"),
    } as typeof defaults;
  } catch {
    return defaults;
  }
}
export const quality = atom(read());
export function configure(change: Partial<typeof defaults>) {
  const value = { ...quality.get(), ...change };
  localStorage.setItem(key, JSON.stringify(value));
  quality.set(value);
}
export function playback(remote: boolean) {
  const q = quality.get();
  const c = (
    navigator as Navigator & {
      connection?: {
        type?: string;
        effectiveType?: string;
        saveData?: boolean;
        downlink?: number;
      };
    }
  ).connection;
  const weak =
    c?.saveData ||
    ["slow-2g", "2g"].includes(c?.effectiveType || "") ||
    (c?.downlink != null && c.downlink < 0.25);
  const mode =
    q.play === "auto"
      ? weak
        ? "weak"
        : c?.type === "cellular" || c?.effectiveType === "3g"
          ? "stream"
          : "normal"
      : q.play;
  if (mode === "original") return "original";
  if (mode === "normal" && !remote) return "audio";
  const rate =
    mode === "weak" ? q.weak : mode === "stream" ? q.stream : q.library;
  return rate ? "opus" + rate : "original";
}
