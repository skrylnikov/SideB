import type { Track } from "./player";
import { Disc3 } from "lucide-react";
import { useState } from "react";
export const time = (n: number) =>
  Math.floor(n / 60) + ":" + String(Math.floor(n % 60)).padStart(2, "0");

export function Cover({
  t, artist, size = 128,
}: { t?: Track; artist?: string; size?: 128 | 640 | 1000 }) {
  const [unavailable, setUnavailable] = useState<string>();
  const key = t && t.id + (t.meshVersion ?? "") + ":" + size;
  if (t?.cover && key !== unavailable)
    return (
      <img
        className="cover"
        alt=""
        loading="lazy"
        decoding="async"
        fetchPriority="low"
        onError={() => setUnavailable(key)}
        src={"/api/tracks/" + t.id + "/cover?size=" + size}
      />
    );
  const name = artist || t?.album || t?.artist;
  if (!name)
    return (
      <span className="cover">
        <Disc3 />
      </span>
    );
  let hue = 0;
  for (const c of name) hue = (31 * hue + c.charCodeAt(0)) % 360;
  return (
    <span
      className={"cover " + (artist ? "monogram" : "sleeve")}
      style={{ backgroundColor: `hsl(${hue} 40% 74%)` }}
      aria-hidden="true"
    >
      {artist && (
        <strong>
          {artist
            .split(/\s+/)
            .slice(0, 2)
            .map((word) => [...word][0])
            .join("")
            .toUpperCase()}
        </strong>
      )}
    </span>
  );
}
