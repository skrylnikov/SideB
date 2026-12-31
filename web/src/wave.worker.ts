import { installEngine } from "./engine";
import type { Job } from "./wavePlanner";
import { planQueue } from "./waveQueue";
import type { Track } from "./player";
import type { SoundIndex } from "./bandit";

let tracks: Track[] = [];
let sound: SoundIndex | undefined;
self.onmessage = ({ data }: MessageEvent<Job>) => {
  if (data.module) installEngine(data.module);
  if (data.tracks) tracks = data.tracks;
  if (data.sound !== undefined) sound = data.sound ?? undefined;
  data.plan.options.sound = sound;
  self.postMessage({ picks: planQueue(tracks, data.plan, 2) });
};
