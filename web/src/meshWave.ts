import { playback, quality } from "./quality";
import type { Track } from "./player";
export type Neighbours = { seed: string; order: string[]; remote: Track[] };

export function fromMesh(t: Partial<Track>): Track {
  if (
    !t.id ||
    !/^(nas|mac|mesh)-[0-9a-f]{32}$/.test(t.id) ||
    !t.meshVersion ||
    !/^[0-9a-f]{64}-\d{1,3}$/.test(t.meshVersion) ||
    typeof t.title !== "string" ||
    typeof t.artist !== "string" ||
    typeof t.album !== "string" ||
    !["Mac", "Synology", "SiftMesh"].includes(t.origin ?? "")
  )
    throw Error("Некорректная запись SiftMesh");
  return {
    id: t.id,
    title: t.title,
    artist: t.artist,
    album: t.album,
    genre: t.genre,
    meshVersion: t.meshVersion,
    ...(/^[a-f0-9]{64}$/.test(t.portrait ?? "") && { portrait: t.portrait }),
    variants: t.variants,
    origin: t.origin,
    energy: null,
    albumArtist: "",
    recording: "",
    release: "",
    track: typeof t.track === "string" ? t.track : "",
    disc: typeof t.disc === "string" ? t.disc : "",
    date: typeof t.date === "string" ? t.date : undefined,
    format: "Torrent v2",
    duration: t.duration || 0,
    cover: t.cover === true,
    revision: 0,
    source: "SiftMesh",
  };
}

export function audioUrl(t: Track, kind: "audio" | "mp3" = "audio") {
  const profile = kind === "mp3" ? kind : playback(!!t.meshVersion);
  return t.meshVersion
    ? "/api/siftmesh/audio/" +
        t.id +
        "/" +
        t.meshVersion +
        "/" +
        profile +
        (quality.get().fast ? "" : "?fast=0")
    : "/api/tracks/" + t.id + "/" + profile;
}
