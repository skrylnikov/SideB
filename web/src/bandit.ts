import { engine } from "./engine.ts";
export const prior = initial().weights;
const size = prior.length;
export type Model = { inverse: number[][]; weights: number[]; count: number };
export type SoundIndex = {
  ids: string[];
  rankings: Record<string, number[][]>;
};
export function initial(): Model {
  return engine<Model>(1, {});
}
export function vector(x: unknown): x is number[] {
  return Array.isArray(x) && x.length === size && x.every(Number.isFinite);
}
export function restoreModel(raw: string | null): Model {
  try {
    const m = JSON.parse(raw || "null");
    if (
      vector(m?.weights) &&
      Array.isArray(m.inverse) &&
      m.inverse.length === size &&
      m.inverse.every(vector) &&
      Number.isSafeInteger(m.count) &&
      m.count >= 0
    )
      return m;
  } catch {}
  return initial();
}
export function score(model: Model, context: number[]) {
  return engine<number>(2, { model, context });
}
export function observe(
  model: Model,
  context: number[],
  kind: "like" | "hide" | "finish",
): Model {
  return engine<Model>(3, { model, context, kind, value: true });
}
type Thresholds = { heard: number; finish: number; skip: number };
let cached: { duration: number; limits: Thresholds } | undefined;
export function thresholds(duration: number) {
  if (!Number.isFinite(duration)) duration = 0;
  if (!cached || cached.duration !== duration)
    cached = { duration, limits: engine<Thresholds>(4, duration) };
  return cached.limits;
}
export function quickSkip(listened: number, duration: number) {
  return duration > 0 && listened < thresholds(duration).skip;
}
export function neighbours(
  data: SoundIndex | undefined,
  id: string | undefined,
  method: string,
) {
  const result = new Map<string, number>();
  if (!data || !id) return result;
  const row = data.rankings[method]?.[data.ids.indexOf(id)];
  // Rankings from different encoders have no shared distance scale.
  row?.forEach((index, rank) =>
    result.set(data.ids[index], 1 / (1 + rank / 12)),
  );
  return result;
}
