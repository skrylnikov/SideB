import { engineModule } from "./engine.ts";
import type { SoundIndex } from "./bandit";
import type { Track } from "./player";
import type { Pick } from "./wave";
import { planQueue, type Plan } from "./waveQueue.ts";

type Request = { tracks: Track[]; plan: Plan; done: (picks: Pick[]) => void };
export type Job = {
  module?: WebAssembly.Module;
  tracks?: Track[];
  sound?: SoundIndex | null;
  plan: Plan;
};

export class WavePlanner {
  private worker?: Worker;
  private sentTracks?: Track[];
  private sentSound?: SoundIndex;
  private latest?: Request;
  private busy = false;

  get pending() {
    return !!this.latest;
  }

  cancel() {
    this.latest = undefined;
  }

  schedule(tracks: Track[], plan: Plan, done: Request["done"]) {
    this.latest = { tracks, plan, done };
    if (!this.busy) this.send(this.latest);
  }

  private send(request: Request) {
    const { tracks, plan } = request;
    const { sound, ...options } = plan.options;
    const fallback = () => {
      this.worker?.terminate();
      this.worker = this.sentTracks = this.sentSound = undefined;
      this.busy = false;
      const next = this.latest;
      this.cancel();
      if (next) next.done(planQueue(next.tracks, next.plan, 2));
    };
    try {
      const module = this.worker ? undefined : engineModule;
      this.worker ??= new Worker(new URL("./wave.worker.ts", import.meta.url), {
        type: "module",
      });
      this.busy = true;
      this.worker.onerror = this.worker.onmessageerror = fallback;
      this.worker.onmessage = ({ data }) => {
        this.busy = false;
        // Only one job runs at a time. Skip intermediate changes to the queue.
        if (this.latest !== request) {
          if (this.latest) this.send(this.latest);
          return;
        }
        this.cancel();
        request.done(data.picks);
      };
      this.worker.postMessage({
        module,
        tracks: this.sentTracks === tracks ? undefined : tracks,
        sound: this.sentSound === sound ? undefined : (sound ?? null),
        plan: { ...plan, options },
      } satisfies Job);
      this.sentTracks = tracks;
      this.sentSound = sound;
    } catch {
      fallback();
    }
  }
}
