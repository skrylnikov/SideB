import { atom } from "nanostores";
import { fromMesh, type Neighbours } from "./meshWave";
import type { Track } from "./player";

export const networkEnabled = atom(
  localStorage.getItem("sideb.meshWave") !== "off",
);
export type AlbumShare = { hash: string; ready: boolean };
export const albumShares = atom<Record<string, AlbumShare>>({});
export const networkAvailable = atom<boolean | null>(false);
export const networkState = atom("");

export function createMeshLookup(
  seedForWave: () => string | undefined,
  onResult: (remote: Track[], changed: boolean) => void,
) {
  let neighbours: Neighbours | undefined;
  let lookup: AbortController | undefined;
  let retryLookup: number | undefined;
  function stop(keepNeighbours = false) {
    window.clearTimeout(retryLookup);
    lookup?.abort();
    if (!keepNeighbours) neighbours = undefined;
  }
  async function inspectNetwork() {
    try {
      const reply = await fetch("/api/siftmesh/albums", {
        signal: AbortSignal.timeout(6000),
      });
      if (reply.status === 404) return;
      if (!reply.ok) throw Error();
      const data = await reply.json();
      if (data.enabled) {
        albumShares.set(data.shares);
        networkAvailable.set(true);
        refreshNetwork();
      }
    } catch {
      networkAvailable.set(null);
    }
  }
  function refreshNetwork(attempt = 0) {
    stop(attempt > 0);
    networkState.set("");
    const seed = seedForWave();
    if (!seed || !networkEnabled.get() || !networkAvailable.get()) return;
    const controller = (lookup = new AbortController());
    const retry = (minimumDelay = 0) => {
      // Publishing runs every 45s. Replication and regrouping may span several cycles.
      const delay = [5, 10, 20, 30, 45, 60][attempt];
      if (!delay) return;
      retryLookup = window.setTimeout(
        () => {
          if (!controller.signal.aborted && seedForWave() === seed)
            refreshNetwork(attempt + 1);
        },
        Math.max(minimumDelay, delay) * 1000,
      );
    };
    networkState.set("Ищем похожие");
    void (async () => {
      try {
        const response = await fetch(
          "/api/siftmesh/wave/" + encodeURIComponent(seed),
          {
            signal: AbortSignal.any([
              controller.signal,
              AbortSignal.timeout(5500),
            ]),
            cache: "no-store",
          },
        );
        if (controller.signal.aborted) return;
        if (response.status === 204 || response.status === 422) {
          networkState.set("Для трека нет сетевых рекомендаций");
          return;
        }
        if (response.status === 202) {
          networkState.set("Обновляем индекс");
          retry();
          return;
        }
        if (response.status === 504) throw new DOMException("", "TimeoutError");
        if (response.status !== 200) throw Error();
        const data = await response.json();
        const remote: Track[] = data.remote.map(fromMesh);
        if (controller.signal.aborted || seedForWave() !== seed) return;
        const unchanged =
          !remote.length &&
          neighbours?.seed === seed &&
          neighbours.order.join() === data.order.join();
        neighbours = { seed, order: data.order, remote };
        networkState.set(
          remote.length
            ? "Похожих из сети · " + remote.length
            : data.order.length
              ? "Похожих в библиотеке по данным сети · " +
                data.order.length +
                (data.partial ? " (частичная выдача)" : "")
              : "Нет похожих треков из сети",
        );
        // Publications are indexed in the background, even while a track plays.
        if (!remote.length && !data.order.length) retry(45);
        onResult(remote, !unchanged);
      } catch (error) {
        if (controller.signal.aborted) return;
        networkState.set(
          error instanceof DOMException && error.name === "TimeoutError"
            ? "Поиск занял слишком долго"
            : "Поиск временно недоступен",
        );
        retry(15);
      }
    })();
  }
  return {
    inspectNetwork,
    refreshNetwork,
    stop,
    get neighbours() {
      return neighbours;
    },
  };
}
