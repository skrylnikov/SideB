import {
  type Track,
  albumShares,
  networkAvailable,
  message,
  library,
  albumKey,
  warmTrack,
  queue,
  index,
  playing,
  playIntent,
  start,
  tune,
  shuffle,
  toggle,
} from "./player";
import { useState, useEffect, useMemo, useRef } from "react";
import { useStore } from "@nanostores/react";
import { api, run, refresh } from "./api";
import { Button, Checkbox, Modal } from "@mantine/core";
import {
  Globe,
  ArrowLeft,
  X,
  Play,
  Radio,
  Shuffle,
  AudioLines,
} from "lucide-react";
import { type Discovery, MeshDiscography } from "./MeshDiscography";
import {
  type ResponseSet,
  searchMesh,
  catalogTracks,
  mergedCatalog,
  type Lookup,
} from "./discoverReleases";
import { artistIndex, performers, trackCount } from "./discography";
import { albumArtist, orderTracks } from "./collection";
import { fromMesh } from "./meshWave";
import { flushSync, createPortal } from "react-dom";
import { ArtistCover, PhotoStack } from "./ArtistPhotos";
import { ArtistCatalog } from "./ArtistCatalog";
import { ArtistProfile } from "./ArtistProfile";
import { Cover, time } from "./Cover";
import { virtual } from "./Virtual";
import { SaveTrack, Favorite } from "./TrackActions";
import { QueueMenu } from "./QueueControls";
import { AddToList } from "./Playlists";

function Sharing({ list }: { list: Track[] }) {
  const [original, originalSet] = useState(false),
    [artwork, artworkSet] = useState(false);
  const shares = useStore(albumShares);
  const [loading, setLoading] = useState(true);
  const [attempt, retry] = useState(0);
  const [failed, setFailed] = useState(false);
  const [publishing, setBusy] = useState(false);
  const [error, setError] = useState("");
  const first = list[0].id;
  const sharedId = [first, ...(list[0].aliases ?? [])].find((id) => shares[id]);
  const share = sharedId ? shares[sharedId] : undefined;
  useEffect(() => {
    let live = true;
    setLoading(true);
    api("siftmesh/albums", undefined, AbortSignal.timeout(6000))
      .then((r) => {
        if (!live) return;
        networkAvailable.set(r.enabled);
        albumShares.set(r.shares);
        if (r.settings?.profiles) {
          originalSet(!!r.settings.profiles.original);
          artworkSet(!!r.settings.profiles.artwork);
        }
        setFailed(false);
      })
      .catch(() => {
        if (live) setFailed(true);
      })
      .finally(() => {
        if (live) setLoading(false);
      });
    return () => {
      live = false;
    };
  }, [first, attempt]);
  if (loading) return <p role="status">Проверяем раздачу…</p>;
  if (failed)
    return (
      <section className="torrent-sharing" role="alert">
        Не удалось проверить раздачу.
        <Button variant="light" onClick={() => retry(attempt + 1)}>
          Повторить
        </Button>
      </section>
    );
  const change = async () => {
    if (
      !share &&
      !window.confirm(
        `Опубликовать «${list[0].album || "Без альбома"}» (${list.length} тр.) через BitTorrent? Любой пир с infohash сможет скачать все файлы. Подтверждаю право на распространение этого альбома${artwork ? " и обложки" : ""}.`,
      )
    )
      return;
    setBusy(true);
    setError("");
    try {
      const answer = await api("siftmesh/albums", {
        ids: sharedId ? [sharedId] : list.map((t) => t.id),
        publish: !share,
        authorized: !share,
        profiles: {
          standard: true,
          compact: null,
          original,
          artwork,
        },
      });
      const updated = { ...albumShares.get() };
      if (share) {
        for (const [id, item] of Object.entries(updated))
          if (item.hash === share.hash) delete updated[id];
      } else {
        for (const t of list)
          updated[t.id] = { hash: answer.hash, ready: true };
      }
      albumShares.set(updated);
    } catch (e) {
      setError(e instanceof Error ? e.message : "Не удалось обновить раздачу");
    } finally {
      setBusy(false);
    }
  };
  return (
    <section className="torrent-sharing">
      {!share && (
        <div>
          <small>Для стриминга · Opus 160 и 64 кбит/с</small>
          <Checkbox
            disabled={publishing}
            label="Опубликовать обложку альбома и миниатюру"
            checked={artwork}
            onChange={(e) => artworkSet(e.target.checked)}
          />
          <Checkbox
            disabled={publishing}
            label="Включить также исходные FLAC"
            checked={original}
            onChange={(e) => originalSet(e.target.checked)}
          />
        </div>
      )}
      <Button
        loading={publishing}
        variant="light"
        leftSection={<Globe size={16} />}
        onClick={change}
      >
        {share ? "Снять с раздачи" : "Раздавать альбом публично"}
      </Button>
      {share &&
        (share.ready ? (
          <button
            onClick={() =>
              navigator.clipboard
                .writeText("magnet:?xt=urn:btmh:1220" + share.hash)
                .then(() => message.set("Magnet скопирован"))
                .catch(() => setError("Нет доступа к буферу обмена"))
            }
          >
            Копировать magnet v2
          </button>
        ) : (
          <small>Раздача приостановлена</small>
        ))}
      {error && <small role="alert">{error}</small>}
    </section>
  );
}

export type DetailPage = {
  portrait?: string;
  list: Track[];
  artist: string;
  sharing?: boolean;
  meshOnly?: boolean;
};

export default function Details({
  initial,
  close,
}: {
  initial: DetailPage;
  close: () => void;
}) {
  const all = useStore(library);
  const [pages, setPages] = useState<(DetailPage | Discovery)[]>([initial]);
  const current = pages[pages.length - 1];
  const discovery = "query" in current ? current : undefined;
  const page = "artist" in current ? current : initial;
  const [results, setResults] = useState(new Map<DetailPage, ResponseSet>());
  const result = results.get(page);
  const seed = page.list[0];
  const query = useMemo(() => {
    if (discovery || page.artist.startsWith("catalog:")) return;
    if (page.artist) {
      const artist = seed?.origin
        ? seed.artist
        : artistIndex(all).people.get(page.artist)?.name;
      return artist ? { artist } : undefined;
    }
    if (seed?.album && (seed.groupArtist || seed.albumArtist || seed.artist))
      return {
        artist: albumArtist(seed),
        album: seed.album,
        year: Number(seed.date?.slice(0, 4)) || undefined,
      };
  }, [page, all, discovery, seed]);
  function receive(data: ResponseSet) {
    setResults((prev) => new Map(prev).set(page, data));
  }
  useEffect(() => {
    if (!query?.album || result || page.sharing) return;
    const c = new AbortController();
    searchMesh(api, query, c.signal)
      .then((data) => {
        if (!c.signal.aborted) receive(data);
      })
      .catch(() => {});
    return () => c.abort();
  }, [page, query, result]);
  const combined = useMemo(() => {
    const remote = page.list.filter((t) => t.meshVersion);
    if (query && result)
      for (const t of catalogTracks(result.entries, query)) {
        try {
          remote.push(fromMesh(t));
        } catch {
          /* Skip malformed offers. */
        }
      }
    return mergedCatalog(all, remote, albumKey);
  }, [page, all, query, result]);
  const artist =
    page.artist && seed?.origin
      ? artistIndex(combined).credit(seed.artist).key
      : page.artist;
  const list = useMemo(() => {
    if (!seed || artist || page.sharing) return page.list;
    const anchor =
      combined.find((t) => t.id === seed.id) ??
      combined.find(
        (t) =>
          t.album.trim().toLowerCase() === seed.album.trim().toLowerCase() &&
          t.artist.trim().toLowerCase() === seed.artist.trim().toLowerCase() &&
          t.title.trim().toLowerCase() === seed.title.trim().toLowerCase() &&
          (!seed.date ||
            !t.date ||
            seed.date.slice(0, 4) === t.date.slice(0, 4)),
      ) ??
      seed;
    const group = combined.filter((t) => albumKey(t) === albumKey(anchor));
    return group.length ? orderTracks(group) : page.list;
  }, [page, combined, artist, seed]);
  const request = useRef<AbortController | null>(null);
  useEffect(() => () => request.current?.abort(), []);
  const back = () => {
    request.current?.abort();
    setPages((prev) => prev.slice(0, -1));
  };
  function search(query: Lookup, retry = false) {
    request.current?.abort();
    const ctrl = new AbortController();
    request.current = ctrl;
    const pending = { query };
    setPages((prev) => [...(retry ? prev.slice(0, -1) : prev), pending]);
    void searchMesh(api, query, ctrl.signal)
      .then((result) => {
        if (!ctrl.signal.aborted)
          setPages((prev) =>
            prev.map((p) => (p === pending ? { query, result } : p)),
          );
      })
      .catch((e) => {
        if (!ctrl.signal.aborted)
          setPages((prev) =>
            prev.map((p) =>
              p === pending
                ? {
                    query,
                    result: { entries: [], received: 0, warnings: [e.message] },
                  }
                : p,
            ),
          );
      });
  }
  const showArtist = !discovery && !!artist;
  const index = useMemo(
    () => (showArtist ? artistIndex(combined) : null),
    [combined, showArtist],
  );
  const openArtist = (key: string) =>
    setPages((prev) => [
      ...prev,
      {
        artist: key,
        list: combined.filter((t) => performers(t).some((c) => c.key === key)),
      },
    ]);
  const openAlbum = (key: string, cover?: HTMLElement | null) => {
    const files = orderTracks(combined.filter((t) => albumKey(t) === key));
    if (!files.length) return;
    const open = () =>
      setPages((prev) => [...prev, { list: files, artist: "" }]);
    if (
      !cover ||
      !document.startViewTransition ||
      matchMedia("(prefers-reduced-motion: reduce)").matches
    )
      return open();
    cover.style.viewTransitionName = "album-sleeve";
    document.startViewTransition(() => flushSync(open));
  };
  const top = useRef<HTMLDivElement>(null);
  const full = !!initial.artist || showArtist;
  const [compact, setCompact] = useState(false);
  const person = index?.people.get(artist);
  const scroll = useRef<number[]>([]);
  useEffect(() => {
    if (!full) return;
    const main = document.querySelector("main");
    const trigger = document.activeElement;
    if (main) main.inert = true;
    return () => {
      if (main) main.inert = false;
      if (trigger instanceof HTMLElement && trigger.isConnected)
        trigger.focus({ preventScroll: true });
    };
  }, [full]);
  useEffect(() => {
    const node = top.current;
    const container = node?.closest<HTMLElement>(
      ".artist-page, .mantine-Modal-content",
    );
    if (!container) return;
    const level = pages.length;
    container.scrollTop = scroll.current[level] ?? 0;
    scroll.current.length = level + 1;
    node?.focus({ preventScroll: true });
    const save = () => {
      scroll.current[level] = container.scrollTop;
      setCompact(container.scrollTop > 240);
    };
    save();
    container.addEventListener("scroll", save);
    return () => container.removeEventListener("scroll", save);
  }, [pages.length]);
  useEffect(() => {
    window.addEventListener("sideb-navigate", close);
    return () => window.removeEventListener("sideb-navigate", close);
  }, [close]);
  const title = (
    <div className="similar">
      {(full || pages.length > 1) && (
        <button onClick={pages.length > 1 ? back : close}>
          <ArrowLeft size={17} /> Назад
        </button>
      )}
      {discovery
        ? "SiftMesh"
        : artist
          ? compact
            ? person?.name
            : ""
          : "Альбом"}
    </div>
  );
  const content = (
    <div
      key={pages.length}
      className="record-content"
      ref={top}
      tabIndex={-1}
      style={{ outline: "none" }}
    >
      {discovery ? (
        <MeshDiscography
          key={pages.length}
          page={discovery}
          all={all}
          search={search}
          openAlbum={openAlbum}
        />
      ) : artist.startsWith("catalog:") ? (
        <article className="artist-profile">
          <div className="artist-hero">
            <div className="artist-art">
              <ArtistCover
                size="profile"
                artist={artist}
                name={artist.slice(8)}
                tracks={[]}
                remote={page.portrait}
              />
            </div>
            <h2>{artist.slice(8)}</h2>
          </div>
          <ArtistCatalog
            meshOnly={initial.meshOnly}
            key={artist}
            name={artist.slice(8)}
            api={api}
            local={all.filter((t) =>
              performers(t).some(
                (a) =>
                  a.name.trim().toLowerCase() === artist.slice(8).toLowerCase(),
              ),
            )}
            close={close}
          />
        </article>
      ) : index ? (
        <ArtistProfile
          meshOnly={initial.meshOnly}
          onCatalog={receive}
          api={api}
          discover={(name) => search({ artist: name })}
          key={artist}
          artist={artist}
          index={index}
          openArtist={openArtist}
          openAlbum={openAlbum}
          close={close}
        />
      ) : (
        <>
          {query && !page.sharing && !result && (
            <small role="status">Ищем в SiftMesh…</small>
          )}
          {result?.warnings
            .filter((w) => !w.startsWith("Включите"))
            .map((w) => (
              <small key={w} role="status">
                {w}
              </small>
            ))}
          <AlbumDetails
            key={page.list[0].id}
            sharing={"sharing" in current && current.sharing}
            list={list}
            close={close}
            openArtist={openArtist}
          />
        </>
      )}
    </div>
  );
  if (full)
    return createPortal(
      <PhotoStack>
        <div
          className="artist-page"
          role="dialog"
          aria-label={artist ? "Исполнитель" : "Альбом"}
          onKeyDown={(e) => {
            if (e.key === "Escape" && !e.defaultPrevented)
              pages.length > 1 ? back() : close();
          }}
        >
          <div className="artist-bar">
            {title}
            <button aria-label="Закрыть" onClick={close}>
              <X size={20} />
            </button>
          </div>
          {content}
        </div>
      </PhotoStack>,
      document.body,
    );
  return (
    <PhotoStack>
      <Modal
        stackId="record"
        opened
        onClose={close}
        size="min(880px, 100%)"
        classNames={{ content: "record-dialog" }}
        xOffset="2vw"
        title={title}
      >
        {content}
      </Modal>
    </PhotoStack>
  );
}

function AlbumDetails({
  sharing,
  list,
  close,
  openArtist,
}: {
  sharing?: boolean;
  list: Track[];
  close: () => void;
  openArtist: (key: string) => void;
}) {
  const network = useStore(networkAvailable);
  const first = list[0];
  useEffect(() => warmTrack(first), [first.id]);
  const q = useStore(queue);
  const current = q[useStore(index)];
  const on = useStore(playing);
  const [adding, add] = useState<Track[] | null>(null);
  const [confirmUndo, askUndo] = useState(false);
  const credits = new Map(
    list.flatMap((t) =>
      performers(t)
        .filter((c) => c.name)
        .map((c) => [c.key, c.name] as const),
    ),
  );
  const genres = [
    ...new Set(
      list.flatMap((t) =>
        (t.genre || "")
          .split(/[;,]/)
          .map((g) => g.trim())
          .filter(Boolean),
      ),
    ),
  ];
  const mb = first.release;
  const artist = albumArtist(first);
  const main = [...credits].find(([, name]) => name === artist);
  const discs = new Set(list.map((t) => t.disc?.split("/")[0] || "1"));
  return (
    <>
      <div className="catalog-head">
        <Cover t={list.find((t) => t.cover) ?? first} size={640} />
        <div>
          <h2>{first.album || "Без альбома"}</h2>
          {main ? (
            <button className="artist-name" onClick={() => openArtist(main[0])}>
              {artist}
            </button>
          ) : (
            <strong>{artist}</strong>
          )}
          <p>
            {[
              first.date?.slice(0, 4),
              ...genres.slice(0, 2),
              trackCount(list.length),
              list.every((t) => t.duration > 0) &&
                Math.round(list.reduce((s, t) => s + t.duration, 0) / 60) +
                  " мин.",
            ]
              .filter(Boolean)
              .join(" · ")}
          </p>
          <div className="artist-actions">
            <Button
              {...playIntent(first)}
              leftSection={<Play size={15} fill="currentColor" />}
              onClick={() => {
                start(list);
                close();
              }}
            >
              Слушать
            </Button>
            <Button
              variant="light"
              leftSection={<Radio size={16} />}
              onClick={() => {
                tune(
                  "Для меня",
                  false,
                  list[Math.floor(Math.random() * list.length)],
                );
                close();
              }}
            >
              Начать волну
            </Button>
            <button
              aria-label="Перемешать альбом"
              title="Перемешать"
              onClick={() => {
                shuffle(list);
                close();
              }}
            >
              <Shuffle size={18} />
            </button>
          </div>
        </div>
      </div>
      {network !== false && list.some((t) => !t.meshVersion) && (
        <details className="share-options" open={sharing}>
          <summary>
            <Globe size={15} /> Раздача альбома
          </summary>
          <Sharing key={first.id} list={list.filter((t) => !t.meshVersion)} />
        </details>
      )}
      <div className="album-songs">
        {virtual(list, (t, i) => {
          const disc = t.disc?.split("/")[0] || "1";
          const active = current === t.id;
          return (
            <div key={t.id}>
              {discs.size > 1 &&
                (!i || disc !== (list[i - 1].disc?.split("/")[0] || "1")) && (
                  <h3>Диск {disc}</h3>
                )}
              <div className={"album-song" + (active ? " active" : "")}>
                <button
                  className="result"
                  {...playIntent(t)}
                  onClick={() => {
                    if (active) toggle();
                    else start(list, i);
                    close();
                  }}
                >
                  <span className="track-number">
                    {active && on ? (
                      <AudioLines size={17} />
                    ) : (
                      t.track?.split("/")[0] || i + 1
                    )}
                  </span>
                  <span>
                    <b>{t.title || "Без названия"}</b>
                    {t.artist && t.artist !== artist && (
                      <small>{t.artist}</small>
                    )}
                  </span>
                  <small>{t.meshVersion ? "SiftMesh" : time(t.duration)}</small>
                </button>
                {t.meshVersion ? (
                  <SaveTrack track={t} api={api} />
                ) : (
                  <Favorite track={t} />
                )}
                <QueueMenu track={t} add={add} />
              </div>
            </div>
          );
        })}
      </div>
      {adding && (
        <AddToList tracks={adding} api={api} close={() => add(null)} />
      )}
      {credits.size > (main ? 1 : 0) && (
        <div className="similar">
          {virtual(
            [...credits].filter(([key]) => key !== main?.[0]),
            ([key, name]) => (
              <button key={key} onClick={() => openArtist(key)}>
                {name}
              </button>
            ),
          )}
        </div>
      )}
      {list.every((t) => t.source === "auto" || !!t.originalAlbum) && (
        <div className="similar">
          {confirmUndo ? (
            <>
              <button
                onClick={() =>
                  run(async () => {
                    await api("enrichment/undo", {
                      release: first.release,
                      revisions: list.map((t) => t.revision),
                    });
                    await refresh();
                    close();
                  })
                }
              >
                Вернуть теги файлов для всего альбома
              </button>
              <button onClick={() => askUndo(false)}>Отмена</button>
            </>
          ) : (
            <button onClick={() => askUndo(true)}>Отменить автоподбор…</button>
          )}
        </div>
      )}
      {mb && /^[0-9a-f-]{36}$/i.test(mb) && (
        <a
          className="result"
          target="_blank"
          rel="noreferrer"
          href={"https://musicbrainz.org/release/" + mb}
        >
          Открыть в MusicBrainz ↗
        </a>
      )}
    </>
  );
}
