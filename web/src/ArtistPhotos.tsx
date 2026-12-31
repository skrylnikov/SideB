import { createContext, useContext, useState } from "react";
import { useStore } from "@nanostores/react";
import { atom } from "nanostores";
import { Button, Modal } from "@mantine/core";
import { Cover } from "./Cover";
import type { ArtistCatalog } from "./ArtistCatalog";
import { message, type Track } from "./player";

type Gallery = {
  hash: string;
  approved: boolean;
  ready: boolean;
  profile: {
    publisher: string;
    automatic?: string;
    thumbSize?: number;
    photos: string[];
    members: { name: string; file: string }[];
    banner: boolean;
    logo: boolean;
  };
};
export const portraits = atom<Record<string, Gallery>>({});
type Profile = {
  details?: import("./discography").ArtistDetails;
  id: string;
  description: string;
  members: { id: string; name: string }[];
  article?: string;
  yandex?: string;
  photo: boolean;
  thumbSize?: number;
};
type Update = { revision: number; artist: string; info: Profile };
export const profiles = atom<Record<string, Update>>({});
export let profileRevision = 0;
export function updateProfiles(rows: Update[] = []) {
  if (!rows.length) return;
  const next = { ...profiles.get() };
  for (const row of rows) {
    if (row.revision <= profileRevision) continue;
    next[row.artist] = row;
    profileRevision = row.revision;
  }
  profiles.set(next);
}
export const photoUrl = (hash: string, file: string) =>
  `/api/artist-photos/${hash}/${file}`;

type Photo = { src: string; name: string };
const ShowPhoto = createContext<(photo: Photo) => void>(() => {});

export function PhotoStack({ children }: { children: React.ReactNode }) {
  const [photo, show] = useState<Photo>();
  return (
    <ShowPhoto.Provider value={show}>
      <Modal.Stack>
        {children}
        <Modal
          stackId="photo"
          opened={!!photo}
          centered
          size="auto"
          padding="sm"
          title={photo?.name}
          closeButtonProps={{ "aria-label": "Закрыть фото" }}
          onClose={() => show(undefined)}
        >
          {photo && (
            <img
              className="artist-full-photo"
              src={photo.src}
              alt={photo.name}
            />
          )}
        </Modal>
      </Modal.Stack>
    </ShowPhoto.Provider>
  );
}

function PhotoViewer({
  src,
  name,
  children,
}: Photo & { children: React.ReactNode }) {
  const show = useContext(ShowPhoto);
  return (
    <button
      type="button"
      className="artist-zoom"
      aria-label={`Открыть фото «${name}»`}
      onClick={() => show({ src, name })}
    >
      {children}
    </button>
  );
}

export function ArtistCover({
  artist,
  name,
  tracks,
  remote,
  size = "thumb",
}: {
  artist: string;
  name: string;
  tracks: Track[];
  remote?: string;
  size?: "thumb" | "card" | "profile";
}) {
  const local = useStore(portraits)[artist];
  const automatic = useStore(profiles)[artist];
  const [failed, setFailed] = useState<string>();
  const hash =
    local?.hash ??
    (!artist.startsWith("id:") &&
      (remote ??
        tracks.find((t) => t.portrait && t.artist === name)?.portrait));
  const published = hash && /^[a-f0-9]{64}$/.test(hash);
  const latest = local?.profile.photos.at(-1);
  const full = published
    ? photoUrl(hash, latest || "thumb.jxl")
    : automatic?.info.photo
      ? `/api/artist-profiles/${automatic.revision}/photo.jxl`
      : undefined;
  const thumbSize = published
    ? local?.profile.thumbSize
    : automatic?.info.thumbSize;
  const src =
    size !== "thumb" && (thumbSize ?? 0) < 512
      ? full
      : published
        ? photoUrl(hash, "thumb.jxl")
        : full?.replace("/photo.jxl", "/thumb.jxl");
  if (src && src !== failed) {
    const image = (
      <img
        className="cover"
        alt=""
        loading="lazy"
        decoding="async"
        fetchPriority={size === "profile" ? "auto" : "low"}
        src={src}
        onError={() => setFailed(src)}
      />
    );
    return size === "profile" && full ? (
      <PhotoViewer src={full} name={name}>
        {image}
      </PhotoViewer>
    ) : (
      image
    );
  }
  return <Cover t={tracks.find((t) => t.cover) ?? tracks[0]} artist={name} size={size === "thumb" ? 128 : 640} />;
}

export function ArtistPhotos({
  artist,
  name,
  gallery,
  api,
}: {
  artist: string;
  name: string;
  gallery?: Gallery;
  api: React.ComponentProps<typeof ArtistCatalog>["api"];
}) {
  const [kind, setKind] = useState("photo");
  const automatic = useStore(profiles)[artist];
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState("");
  const cached = automatic?.info.photo
    ? `/api/artist-profiles/${automatic.revision}/photo.jxl`
    : undefined;
  async function change(file?: File | "cached", member = "") {
    if (busy) return;
    if (file instanceof File && (!file.size || file.size > 10 * 1024 * 1024))
      return setError("Выберите непустой файл до 10 МиБ.");
    if (
      !window.confirm(
        file === "cached"
          ? `Опубликовать фото «${name}» из Яндекс Музыки в BitTorrent? Снимок и имя станут общедоступны, пиры увидят ваш IP. SiftMesh получит ссылку с разрешёнными записями. Подтвердите, что у вас есть права на распространение этого снимка.`
          : file
            ? `Опубликовать всю галерею «${name}» в BitTorrent? Фотографии и имена станут общедоступны, пиры увидят ваш IP. SiftMesh получит ссылку с разрешёнными записями. Подтвердите, что у вас есть права на публикацию.`
            : "Остановить раздачу и убрать ссылку из новых публикаций? Локальные файлы и копии у других пиров останутся.",
      )
    )
      return;
    const params = new URLSearchParams({
      artist,
      kind: file === "cached" ? "photo" : file ? kind : "withdraw",
    });
    if (gallery) params.set("previous", gallery.hash);
    if (file) params.set("authorized", "true");
    if (file instanceof File && kind === "member")
      params.set("member", member.trim());
    setBusy(true);
    setError("");
    try {
      let body: Blob;
      if (file === "cached") {
        if (!cached) return;
        const response = await fetch(cached, {
          headers: { Accept: "image/jxl" },
        });
        if (
          !response.ok ||
          response.headers.get("content-type") !== "image/jxl"
        )
          throw Error("Фото недоступно. Обновите карточку исполнителя.");
        body = await response.blob();
      } else body = file ?? new Blob();
      const result = await api("artist-photos?" + params, body);
      portraits.set({
        ...portraits.get(),
        [artist]: result
          ? { ...result, approved: true, ready: true }
          : { ...gallery, approved: false, ready: false },
      });
    } catch (e) {
      setError((e as Error).message);
    } finally {
      setBusy(false);
    }
  }
  const photos = gallery && [
    ...gallery.profile.photos
      .slice()
      .reverse()
      .map((file, i) => ({ file, name: i === 0 ? "Аватар" : name })),
    ...gallery.profile.members,
  ];
  return (
    <details className="artist-photos">
      <summary>
        Фотографии{" "}
        {gallery &&
          `· ${gallery.approved ? (gallery.ready ? "В раздаче" : gallery.profile.automatic ? "Автопубликация приостановлена" : "Раздача недоступна") : "Только локально"}`}
      </summary>
      {gallery?.profile.automatic && <p>Фото из Яндекс Музыки</p>}
      {!gallery && cached && (
        <div className="artist-gallery">
          <PhotoViewer src={cached} name={name}>
            <img loading="lazy" alt="" src={cached} />
          </PhotoViewer>
          <div>
            <p>Из Яндекс Музыки · только локально</p>
            <Button
              size="xs"
              variant="light"
              onClick={() => change("cached")}
              disabled={busy}
            >
              Опубликовать это фото
            </Button>
          </div>
        </div>
      )}
      {gallery && (
        <div className="artist-gallery">
          {photos?.map(({ file, name }) => (
            <PhotoViewer
              key={file}
              src={photoUrl(gallery.hash, file)}
              name={name}
            >
              <img loading="lazy" alt="" src={photoUrl(gallery.hash, file)} />
              {name}
            </PhotoViewer>
          ))}
        </div>
      )}
      <p>
        Последнее загруженное вами фото становится аватаром. Большие снимки
        уменьшаются до 1600 пикселей по длинной стороне. До 10 МиБ на файл. JPEG
        до 50 Мп, JPEG XL и PNG до 32 Мп.
      </p>
      <form
        onSubmit={(e) => {
          e.preventDefault();
          const form = e.currentTarget;
          const data = new FormData(form);
          const file = data.get("file");
          if (file instanceof File)
            void change(file, String(data.get("member") ?? ""));
        }}
      >
        {gallery && (
          <select
            aria-label="Тип изображения"
            value={kind}
            onChange={(e) => setKind(e.target.value)}
            disabled={busy}
          >
            <option value="photo">Фото исполнителя</option>
            <option value="member">Фото участника</option>
            <option value="banner">Фон страницы</option>
            <option value="logo">Логотип</option>
          </select>
        )}
        {kind === "member" && (
          <input
            name="member"
            placeholder="Имя участника"
            aria-label="Имя участника"
            required
            maxLength={100}
            disabled={busy}
          />
        )}
        <input
          key={gallery?.hash}
          type="file"
          name="file"
          aria-label="Изображение"
          accept=".jxl,image/jxl,image/png,image/jpeg"
          required
          disabled={busy}
        />
        <Button size="xs" type="submit" loading={busy}>
          Опубликовать
        </Button>
        {gallery?.approved && gallery.ready && (
          <Button
            type="button"
            size="xs"
            variant="light"
            onClick={async () => {
              const magnet = "magnet:?xs=urn:btpk:" + gallery.profile.publisher;
              try {
                await navigator.clipboard.writeText(magnet);
                message.set("Magnet с обновлениями скопирован");
              } catch {
                window.prompt("Скопируйте magnet с обновлениями", magnet);
              }
            }}
          >
            Копировать magnet с обновлениями
          </Button>
        )}
        {gallery?.approved && (
          <Button
            size="xs"
            variant="light"
            type="button"
            disabled={busy}
            onClick={() => change()}
          >
            Снять с раздачи
          </Button>
        )}
      </form>
      {error && <p role="alert">{error}</p>}
    </details>
  );
}
