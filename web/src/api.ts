import { atom } from "nanostores";
import { type MeshPreview, readMeshStream } from "./discoverReleases";
import { message, refreshIndex, update } from "./player";
import { profileRevision, updateProfiles, portraits } from "./ArtistPhotos";
import { syncListener } from "./listener";

export const signed = atom<boolean | null>(null);

export async function api(
  path: string,
  body?: unknown,
  signal?: AbortSignal,
  preview?: (data: MeshPreview) => void,
) {
  const r = await fetch(
    "/api/" + path,
    body === undefined
      ? { signal, priority: path === "siftmesh" ? "high" : "auto" }
      : {
          method: "POST",
          signal,
          headers: {
            "Content-Type":
              body instanceof Blob
                ? "application/octet-stream"
                : "application/json",
            "x-sideb": "1",
            ...(preview ? { Accept: "application/x-ndjson" } : {}),
          },
          body: body instanceof Blob ? body : JSON.stringify(body),
        },
  );
  if (r.status === 401) {
    signed.set(false);
    throw Error(path === "login" ? "Неверный пароль" : "");
  }
  if (r.status === 409 && path.startsWith("tracks/"))
    throw Error("Данные изменились. Откройте трек заново.");
  if (r.status === 409 && path === "playlists")
    throw Error("Плейлист уже изменён. Откройте его заново.");
  if (r.status === 409 && (path === "metadata" || path === "enrichment/undo"))
    throw Error("Данные изменились. Закройте окно и откройте альбом заново.");
  if (r.status === 404 && path.startsWith("search/releases?source=lastfm&"))
    return [];
  if (r.status === 404 && path === "siftmesh")
    throw Error(
      "Эта версия сервера ещё не поддерживает SiftMesh. Перезапустите SideB после обновления.",
    );
  if (!r.ok) throw Error((await r.text()) || "Ошибка сервера");
  if (
    preview &&
    r.body &&
    r.headers.get("content-type")?.startsWith("application/x-ndjson")
  )
    return readMeshStream(r.body, preview);
  return r.status === 204 || r.status === 202 ? null : r.json();
}

export function run(fn: () => Promise<void>) {
  fn().catch((e) => message.set(e.message));
}

export const scan = atom("");

let version = -1;
let requested = 0;
let applied = 0;

export async function refresh() {
  const request = ++requested;
  const r = await api(`tracks?version=${version}&profiles=${profileRevision}`);
  await syncListener();
  // A slow poll can return after a refresh triggered by an edit.
  if (request < applied) return;
  applied = request;
  updateProfiles(r.profiles);
  if (r.index) refreshIndex(r.index);
  if (r.tracks) {
    portraits.set(r.portraits ?? {});
    update(r.tracks);
  }
  version = r.version;
  scan.set(r.scan);
  signed.set(true);
}
