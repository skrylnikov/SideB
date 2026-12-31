import { useState, useEffect, useMemo } from "react";
import { virtual } from "./Virtual";
import { type Track, albumKey, playIntent, enqueue, start } from "./player";
import { type DetailPage } from "./LibraryDetails";
import {
  type ResponseSet,
  searchMesh,
  catalogTracks,
} from "./discoverReleases";
import { api } from "./api";
import { fromMesh } from "./meshWave";
import { performers } from "./discography";
import { ArtistCover } from "./ArtistPhotos";
import { albumArtist } from "./collection";
import { Cover } from "./Cover";
import { ListMusic, ListPlus } from "lucide-react";

function SearchSection<T>({
  title,
  items,
  error,
  render,
}: {
  title: string;
  items?: T[];
  error?: string;
  render: (item: T, i: number) => React.ReactNode;
}) {
  const [expanded, expand] = useState(false);
  const count = items?.length ?? 0;
  return (
    <section className="search-section">
      <div className="home-heading">
        <h2>
          {title} {items ? "· " + count : !error ? "· Ищем…" : ""}
        </h2>
        {count > 6 && (
          <button aria-expanded={expanded} onClick={() => expand(!expanded)}>
            {expanded ? "Свернуть" : "Все " + count}
          </button>
        )}
      </div>
      {error && <small role="status">{error}</small>}
      {items && virtual(expanded ? items : items.slice(0, 6), render)}
    </section>
  );
}

export default function GlobalSearch({
  query,
  tracks,
  view,
  openAlbum,
  playlist,
}: {
  query: string;
  tracks: Track[];
  view: (page: DetailPage) => void;
  openAlbum: (t: Track) => void;
  playlist: (id: number) => void;
}) {
  const [lists, updateLists] = useState<import("./collection").List[]>();
  const [mesh, receive] = useState<ResponseSet>();
  const [errors, fail] = useState<Record<string, string>>({});
  useEffect(() => {
    const c = new AbortController(),
      signal = c.signal;
    function load<T>(
      key: string,
      request: Promise<T>,
      save: (data: T) => void,
    ) {
      request
        .then((data) => {
          if (!signal.aborted) save(data);
        })
        .catch((e) => {
          if (!signal.aborted)
            fail((prev) => ({
              ...prev,
              [key]: e.message || "Источник недоступен",
            }));
        });
    }
    load("playlists", api("playlists", undefined, signal), updateLists);
    load(
      "mesh",
      searchMesh(api, { artist: query }, signal, undefined, receive),
      receive,
    );
    return () => c.abort();
  }, [query]);
  const normalize = (s: string) =>
    s.trim().replace(/\s+/gu, " ").toLowerCase().replaceAll("ё", "е");
  const term = normalize(query);
  const contains = (s: string) => normalize(s).includes(term);
  const hits = useMemo(
    () =>
      mesh?.entries.map((e) => {
        if (!e.playable) return e;
        try {
          return { ...e, playable: fromMesh(e.playable) };
        } catch {
          return { ...e, playable: undefined };
        }
      }),
    [mesh],
  );
  const top = useMemo(() => {
    const local = tracks.filter((t) =>
      performers(t).some((a) => normalize(a.name) === term),
    );
    const list = [...local, ...catalogTracks(hits ?? [], { artist: query })];
    const artist =
      list.length &&
      performers(list[0]).find((a) => normalize(a.name) === term);
    if (artist) return { name: artist.name, artist: artist.key, list };
    const matches = hits?.filter(
      ({ card, stale }) => !stale && normalize(card.artist) === term,
    );
    const name = matches?.[0]?.card.artist;
    const portrait = matches?.find((h) => h.portrait)?.portrait;
    if (name) return { name, artist: "catalog:" + name, list: [], portrait };
  }, [tracks, hits, query, term]);
  const groups = useMemo(() => {
    const seen = new Map<
      string,
      { name: string; open: () => void; image: React.ReactNode }
    >();
    for (const t of tracks) {
      for (const a of performers(t))
        if (a.key !== top?.artist && contains(a.name))
          seen.set("artist:" + a.key, {
            name: "Исполнитель · " + a.name,
            image: (
              <span className="artist-thumb">
                <ArtistCover
                  size="thumb"
                  artist={a.key}
                  name={a.name}
                  tracks={[t]}
                />
              </span>
            ),
            open: () => view({ artist: a.key, list: [t] }),
          });
      if (contains(t.album))
        seen.set("album:" + albumKey(t), {
          name: "Альбом · " + t.album + " · " + albumArtist(t),
          image: <Cover t={t} />,
          open: () => openAlbum(t),
        });
    }
    return [
      ...seen.values(),
      ...(lists ?? [])
        .filter((l) => contains(l.name))
        .map((l) => ({
          name: "Плейлист · " + l.name,
          image: <ListMusic size={20} />,
          open: () => playlist(l.id!),
        })),
    ];
  }, [tracks, query, lists, view, openAlbum, playlist, top]);
  function song(t: Track, play: () => void) {
    return (
      <div className="search-line" key={t.id}>
        <button {...playIntent(t)} onClick={play}>
          <Cover t={t} />
          <span>
            {t.title}
            <small>
              {t.artist} · {t.album}
            </small>
          </span>
        </button>
        {t.artist && (
          <button
            onClick={() => view({ artist: performers(t)[0].key, list: [t] })}
          >
            Исполнитель
          </button>
        )}
        <button
          aria-label={"В очередь · " + t.title}
          onClick={() => enqueue(t, false)}
        >
          <ListPlus size={18} />
        </button>
      </div>
    );
  }
  return (
    <div className="global-search">
      <h1>Поиск · {query}</h1>
      {top && (
        <button
          className="search-artist"
          disabled={!!mesh?.preview && !top.list.length}
          onClick={() => view(top)}
        >
          <ArtistCover
            size="card"
            artist={top.artist}
            name={top.name}
            tracks={top.list}
            remote={top.portrait}
          />
          <span>
            <b>{top.name}</b>
            <small>Исполнитель</small>
          </span>
        </button>
      )}
      {(!!groups.length || errors.playlists) && (
        <SearchSection
          title="В медиатеке"
          items={groups}
          error={errors.playlists}
          render={(g, i) => (
            <button key={i} className="search-line" onClick={g.open}>
              {g.image}
              <span>{g.name}</span>
            </button>
          )}
        />
      )}
      <SearchSection
        title="Треки в медиатеке"
        items={tracks}
        render={(t, i) => song(t, () => start(tracks, i))}
      />
      <SearchSection
        title="SiftMesh"
        items={hits}
        error={errors.mesh || mesh?.warnings.join(" ")}
        render={({ card, playable: t }, i) =>
          t ? (
            song(t, () => start([t]))
          ) : (
            <div className="search-line" key={i}>
              {card?.artist} · {card?.title} · {card?.album}
              {!mesh?.preview && <small>Нет аудио</small>}
            </div>
          )
        }
      />
    </div>
  );
}
