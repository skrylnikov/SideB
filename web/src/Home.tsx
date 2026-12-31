import { useEffect, useMemo, useState } from "react";
import { useStore } from "@nanostores/react";
import { ChevronRight, Play } from "lucide-react";
import { ArtistCover } from "./ArtistPhotos";
import { Cover } from "./Cover";
import {
  albumArtist,
  orderTracks,
  unfinishedAlbums,
  type Api,
} from "./collection";
import { artistIndex, performers, similarArtists } from "./discography";
import {
  albumKey,
  index,
  playing,
  position,
  queue,
  soundIndex,
  start,
  taste,
  toggle,
  wave,
  type Track,
} from "./player";
import { identity } from "./wave";

function CurrentTrack({ track }: { track: Track }) {
  const at = useStore(position);
  return (
    <button onClick={toggle} aria-label={"Продолжить · " + track.title}>
      <Cover t={track} />
      <span>
        <b>{track.title}</b>
        <small>{track.artist}</small>
        <progress
          aria-label="Позиция в треке"
          value={at}
          max={track.duration || 1}
        />
      </span>
    </button>
  );
}

function Mix({ title, tracks }: { title: string; tracks: Track[] }) {
  if (!tracks.length) return null;
  return (
    <>
      <div className="home-heading">
        <h2>{title}</h2>
        <button onClick={() => start(tracks)}>
          <Play size={14} fill="currentColor" />
          Слушать всё
        </button>
      </div>
      <div className="resume">
        {tracks.slice(0, 3).map((t, i) => (
          <button key={t.id} onClick={() => start(tracks, i)}>
            <Cover t={t} />
            <span>
              <b>{t.title}</b>
              <small>{t.artist}</small>
            </span>
          </button>
        ))}
      </div>
    </>
  );
}

export function HomeShelves({
  api,
  recent,
  openAlbum,
  openArtist,
  changeGroup,
}: {
  api: Api;
  recent: Track[];
  openAlbum: (track: Track) => void;
  openArtist: (artist: string, list: Track[]) => void;
  changeGroup: (group: string) => void;
}) {
  const profile = useStore(taste),
    sound = useStore(soundIndex);
  const currentId = useStore(queue)[useStore(index)];
  const mode = useStore(wave),
    on = useStore(playing);
  const byId = useMemo(() => new Map(recent.map((t) => [t.id, t])), [recent]);
  const current = byId.get(currentId);
  const resume = !mode && !on && current;
  const shelf = useMemo(() => {
    const albums = new Map<string, Track>();
    for (const t of recent) {
      if (!t.album) continue;
      const key = albumKey(t);
      if (!albums.has(key)) albums.set(key, t);
      if (albums.size === 5) break;
    }
    return [...albums.values()];
  }, [recent]);
  const unfinished = useMemo(
    () =>
      unfinishedAlbums(recent, profile, albumKey)
        .filter(
          ({ list }) => !current || albumKey(current) !== albumKey(list[0]),
        )
        .sort((a, b) => b.last - a.last)
        .slice(0, 3)
        .map(({ list, rest }) => ({ list, rest: orderTracks(rest) })),
    [recent, profile, current],
  );
  const forgotten = useMemo(() => {
    const cutoff = Date.now() - 30 * 86400000;
    return recent
      .filter((t) => {
        const p = profile[identity(t)];
        return p?.lastHeard && p.lastHeard < cutoff && !p.hidden;
      })
      .sort(
        (a, b) =>
          profile[identity(a)].lastHeard! - profile[identity(b)].lastHeard!,
      )
      .slice(0, 30);
  }, [recent, profile]);
  const hasSound = !!sound;
  const catalog = useMemo(
    () => (hasSound ? artistIndex(recent) : null),
    [recent, hasSound],
  );
  const similar = useMemo(() => {
    if (!catalog || !sound || !current?.artist) return [];
    return similarArtists(catalog, performers(current)[0].key, sound).map(
      (id) => catalog.people.get(id)!,
    );
  }, [catalog, sound, current]);
  const personalized = useMemo(
    () =>
      recent.some((t) => {
        const p = profile[identity(t)];
        return p?.liked || p?.heard;
      }),
    [recent, profile],
  );
  const [mix, setMix] = useState<string[]>([]);
  useEffect(() => {
    if (!personalized) return;
    const controller = new AbortController();
    api(
      "recommendations",
      { mode: 0, limit: 12, seed: Math.floor(Math.random() * 2 ** 32) },
      controller.signal,
    )
      .then((picks: { id: string }[]) => {
        if (!controller.signal.aborted) setMix(picks.map((p) => p.id));
      })
      .catch(() => {
        if (!controller.signal.aborted) setMix([]);
      });
    return () => controller.abort();
  }, [api, recent, personalized]);
  return (
    <>
      {(resume || unfinished.length > 0) && (
        <>
          <div className="home-heading">
            <h2>Продолжить</h2>
            <button
              aria-label="История прослушиваний"
              onClick={() => changeGroup("История")}
            >
              История <ChevronRight size={15} />
            </button>
          </div>
          <div className="resume">
            {resume && <CurrentTrack track={resume} />}
            {unfinished.slice(0, resume ? 2 : 3).map(({ list, rest }) => {
              const t = rest[0];
              const count = list.length - rest.length;
              return (
                <button
                  key={t.id}
                  onClick={() => start(rest)}
                  title={"Далее · " + t.title}
                >
                  <Cover t={list.find((x) => x.cover) ?? t} />
                  <span>
                    <b>{t.album || t.title}</b>
                    <small>{albumArtist(t)}</small>
                    <progress
                      aria-label={
                        "Прослушано треков · " + count + " из " + list.length
                      }
                      value={count}
                      max={list.length}
                    />
                  </span>
                </button>
              );
            })}
          </div>
        </>
      )}
      {!!shelf.length && (
        <>
          <div className="home-heading">
            <h2>
              {recent[0]?.added ? "Недавно добавлены" : "Альбомы из библиотеки"}
            </h2>
            <button onClick={() => changeGroup("Альбомы")}>
              Все альбомы <ChevronRight size={15} />
            </button>
          </div>
          <div className="grid shelf">
            {shelf.map((t) => (
              <button key={t.id} title={t.album} onClick={() => openAlbum(t)}>
                <Cover t={t} size={640} />
                <b>{t.album}</b>
                <small>{albumArtist(t)}</small>
              </button>
            ))}
          </div>
        </>
      )}
      {personalized && (
        <Mix
          title="Для тебя"
          tracks={mix
            .map((id) => byId.get(id))
            .filter((t): t is Track => !!t && !profile[identity(t)]?.hidden)}
        />
      )}
      <Mix title="Давно не слушали" tracks={forgotten} />
      {!!similar.length && (
        <>
          <div className="home-heading">
            <h2>Похожи на {current?.artist}</h2>
          </div>
          <div className="grid shelf portraits">
            {similar.map((p) => (
              <button key={p.key} onClick={() => openArtist(p.key, p.tracks)}>
                <ArtistCover
                  size="card"
                  artist={p.key}
                  name={p.name}
                  tracks={p.tracks}
                />
                <b>{p.name}</b>
              </button>
            ))}
          </div>
        </>
      )}
    </>
  );
}
