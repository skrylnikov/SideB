import type { Track } from "./player";
import type { Neighbours } from "./meshWave";
import {
  recommendNext,
  type Mode,
  type Options,
  type Pick,
  type Profile,
} from "./wave.ts";

export type Plan = {
  mode: Mode;
  recent: Track[];
  profile: Profile;
  failed: Set<string>;
  options: Options;
  neighbours?: Neighbours;
};

export function planQueue(
  tracks: Track[],
  plan: Plan,
  count: number,
  change = false,
) {
  const { mode, profile, failed, options, neighbours } = plan;
  const recent = [...plan.recent];
  const picks: Pick[] = [];
  while (picks.length < count) {
    const last = recent.at(-1);
    const mesh =
      !change && neighbours?.seed === last?.id ? neighbours : undefined;
    const pick = (pool: Track[]) =>
      recommendNext(pool, mode, profile, recent, failed, change, {
        ...options,
        meshOrder: mesh?.order,
      });
    const discovery =
      mesh && mode === "Незнакомое" && !last?.origin
        ? pick(mesh.remote)
        : undefined;
    const next = discovery ?? pick(mesh ? [...tracks, ...mesh.remote] : tracks);
    if (!next) break;
    picks.push(next);
    recent.push(next.track);
    if (recent.length > 80) recent.shift();
    change = false;
  }
  return picks;
}
