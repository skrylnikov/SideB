import { useState } from "react";
import { useStore } from "@nanostores/react";
import { Download, Heart } from "lucide-react";
import { like, taste, type Track } from "./player";
import { identity } from "./wave";
import { quality } from "./quality";
import type { Api } from "./collection";

export function Favorite({ track }: { track: Track }) {
  const liked = !!useStore(taste)[identity(track)]?.liked;
  return (
    <button
      className="favorite"
      aria-label={"Нравится · " + track.title}
      aria-pressed={liked}
      onClick={() => like(track)}
    >
      <Heart size={17} fill={liked ? "currentColor" : "none"} />
    </button>
  );
}

export type Stage = { format: string; rate: number };
export function chain(stages: Stage[]) {
  return stages
    .map(
      (s) =>
        (s.format === "opus" ? "Opus" : s.format.toUpperCase()) +
        (s.rate ? " " + s.rate : ""),
    )
    .join(" → ");
}

export function SaveTrack({ track, api }: { track: Track; api: Api }) {
  const [state, set] = useState(""),
    [busy, wait] = useState(false);
  return (
    <button
      aria-label="Сохранить в библиотеку"
      title={
        state ||
        [
          "Сохранить в библиотеку",
          ...(track.variants || []).map((v) =>
            chain([...(v.parents || []), v]),
          ),
        ].join("\n")
      }
      disabled={busy || state === "В очереди"}
      onClick={async () => {
        const q = quality.get();
        wait(true);
        try {
          await api("siftmesh/saved", {
            id: track.id,
            version: track.meshVersion,
            target: q.library,
            economy: q.economy,
            upgrade: q.upgrade,
            original: q.original,
          });
          set("В очереди");
        } catch {
          set("Ошибка. Повторить");
        } finally {
          wait(false);
        }
      }}
    >
      {state || <Download size={17} />}
    </button>
  );
}
