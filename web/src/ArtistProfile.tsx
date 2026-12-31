import {
  ArtistCover,
  ArtistPhotos,
  photoUrl,
  portraits,
  profiles,
} from "./ArtistPhotos";
import { ArtistCatalog } from "./ArtistCatalog";
import { virtual } from "./Virtual";
import { Favorite } from "./TrackActions";
import { useRef, useEffect, useMemo, useState } from "react";
import { useStore } from "@nanostores/react";
import { Button } from "@mantine/core";
import { ChevronLeft, ChevronRight, Globe, Play, Radio } from "lucide-react";
import {
  albumKey,
  playIntent,
  warmTrack,
  soundIndex,
  start,
  toggle,
  queue,
  index,
  tune,
  playing,
  type Track,
} from "./player";
import {
  artistIndex,
  discography,
  rankedTracks,
  releaseSections,
  trackCount,
  similarArtists,
} from "./discography";
import { Cover, time } from "./Cover";
import { searchable } from "./discoverReleases";

function Tracks({
  tracks,
  close,
  offset = 0,
  paged = false,
}: {
  tracks: Track[];
  close?: () => void;
  offset?: number;
  paged?: boolean;
}) {
  const q = useStore(queue);
  const on = useStore(playing);
  const current = q[useStore(index)];
  return (
    <>
      {virtual(paged ? tracks.slice(offset, offset + 5) : tracks, (t, i) => (
        <div className="artist-track" key={t.id}>
          <button
            className={current === t.id ? "artist-row active" : "artist-row"}
            {...playIntent(t)}
            onClick={() => {
              if (current === t.id) toggle();
              else start(tracks, offset + i);
              close?.();
            }}
          >
            <small className="track-no">
              {current === t.id && on ? (
                <i className="meters" aria-label="Играет" />
              ) : (
                offset + i + 1
              )}
            </small>
            <Cover t={t} />
            <span>
              <b>{t.title || "Без названия"}</b>
              <small>{[t.artist, t.album].filter(Boolean).join(" · ")}</small>
            </span>
            <small>{t.meshVersion ? "SiftMesh" : time(t.duration)}</small>
          </button>
          <Favorite track={t} />
        </div>
      ))}
    </>
  );
}

function TrackList({
  title,
  tracks,
  close,
}: {
  title: string;
  tracks: Track[];
  close: () => void;
}) {
  const [expanded, setExpanded] = useState(false);
  if (!tracks.length) return null;
  return (
    <details
      className="artist-list"
      onToggle={(e) => setExpanded(e.currentTarget.open)}
    >
      <summary>
        {title} <span>{tracks.length}</span>
      </summary>
      {expanded && <Tracks tracks={tracks} close={close} />}
    </details>
  );
}

export function ArtistProfile({
  api,
  artist,
  index,
  openArtist,
  openAlbum,
  discover,
  onCatalog,
  meshOnly,
  close,
}: {
  api: React.ComponentProps<typeof ArtistCatalog>["api"];
  artist: string;
  meshOnly?: boolean;
  onCatalog: React.ComponentProps<typeof ArtistCatalog>["onCatalog"];
  index: ReturnType<typeof artistIndex>;
  openArtist: (key: string) => void;
  openAlbum: (key: string, cover?: HTMLElement | null) => void;
  discover: (artist: string) => void;
  close: () => void;
}) {
  const sound = useStore(soundIndex);
  const gallery = useStore(portraits)[artist];
  const profile = useStore(profiles)[artist];
  const info = profile?.info;
  const [page, turn] = useState(0);
  const touch = useRef<{ clientX: number; clientY: number } | null>(null);
  const banner = gallery?.profile.banner
    ? photoUrl(gallery.hash, "banner.jxl")
    : gallery?.profile.photos.length
      ? photoUrl(gallery.hash, gallery.profile.photos.at(-1)!)
      : info?.photo
        ? `/api/artist-profiles/${profile.revision}/photo.jxl`
        : undefined;
  const [all, showAll] = useState(false);
  const p = useMemo(
    () => discography(index, artist, albumKey),
    [index, artist],
  );
  const similar = useMemo(
    () => similarArtists(index, artist, sound),
    [index, artist, sound],
  );
  const { tracks, popular } = useMemo(
    () => rankedTracks(p?.tracks ?? [], info?.details?.top),
    [p, info],
  );
  const first = tracks[0];
  useEffect(() => warmTrack(first), [first?.id]);
  if (!p) return <p>Исполнителя больше нет в библиотеке.</p>;
  const { albums, standalone, collaborations, compositions } = p;
  const last = Math.max(0, Math.ceil(tracks.length / 5) - 1);
  const current = Math.min(page, last);
  const sections = releaseSections(albums, artist, info?.details?.dates);
  const genres = [
    ...new Set(
      tracks.flatMap((t) =>
        (t.genre || "")
          .split(/[;,]/)
          .map((g) => g.trim())
          .filter(Boolean),
      ),
    ),
  ];
  const mb =
    artist.startsWith("id:") && /^[0-9a-f-]{36}$/i.test(artist.slice(3))
      ? artist.slice(3)
      : "";
  const related = (
    title: string,
    keys: Iterable<string>,
    distinguish = false,
  ) => {
    const ids = [...keys];
    if (!ids.length) return null;
    return (
      <section>
        <h3>{title}</h3>
        <div className="artist-links">
          {virtual(ids, (key) => {
            const person = index.people.get(key)!;
            return (
              <button key={key} onClick={() => openArtist(key)}>
                {person.name}
                {distinguish &&
                  " · " + (key.startsWith("id:") ? key.slice(3) : "без ID")}
                {person.candidates.length > 0 && " · уточнить"}
              </button>
            );
          })}
        </div>
      </section>
    );
  };
  return (
    <article className="artist-profile">
      <div className="artist-hero">
        <div className="artist-poster" aria-hidden="true">
          {banner && (
            <img
              key={banner}
              src={banner}
              alt=""
              onError={(e) => (e.currentTarget.hidden = true)}
            />
          )}
        </div>
        <div className="artist-art">
          <ArtistCover
            size="profile"
            artist={artist}
            name={p.name || "?"}
            tracks={tracks}
          />
        </div>
        <div>
          {gallery?.profile.logo && (
            <img
              className="artist-logo"
              alt=""
              src={photoUrl(gallery.hash, "logo.jxl")}
            />
          )}
          <small>Исполнитель</small>
          <h2>{p.name || "Без исполнителя"}</h2>
          {tracks.length > 0 ? (
            <p>
              {[
                trackCount(tracks.length),
                albums.length && trackCount(albums.length, "релиз"),
              ]
                .filter(Boolean)
                .join(" · ")}
            </p>
          ) : (
            <p>
              {p.candidates.length
                ? "В коллекции есть тёзки. Уточните, чью дискографию открыть."
                : "В коллекции нет записей с этим исполнителем."}
            </p>
          )}
        </div>
        {!!tracks.length && (
          <div className="artist-actions">
            <Button
              {...playIntent(tracks[0])}
              leftSection={<Play size={15} fill="currentColor" />}
              onClick={() => {
                start(tracks);
              }}
            >
              Слушать
            </Button>
            <Button
              variant="light"
              leftSection={<Radio size={17} />}
              onClick={() => {
                tune(
                  "Для меня",
                  false,
                  tracks[Math.floor(Math.random() * tracks.length)],
                );
              }}
            >
              Моя волна
            </Button>
          </div>
        )}
      </div>
      <div className="artist-columns">
        <div>
          {related("Исполнители с этим именем", p.candidates, true)}
          {!!tracks.length && (
            <section>
              <div className="artist-pager">
                <h3
                  title={
                    popular
                      ? "По топу Deezer, затем остальные треки"
                      : undefined
                  }
                >
                  {popular
                    ? "Популярные треки"
                    : albums.length
                      ? "Треки"
                      : "Без альбома"}
                </h3>
                {last > 0 && (
                  <>
                    <button aria-expanded={all} onClick={() => showAll(!all)}>
                      {all ? "Свернуть" : "Все " + tracks.length}
                    </button>
                    {!all && (
                      <>
                        <button
                          aria-label="Предыдущие треки"
                          disabled={!current}
                          onClick={() => turn(current - 1)}
                        >
                          <ChevronLeft size={18} />
                        </button>
                        <button
                          aria-label="Следующие треки"
                          disabled={current === last}
                          onClick={() => turn(current + 1)}
                        >
                          <ChevronRight size={18} />
                        </button>
                      </>
                    )}
                  </>
                )}
              </div>
              <div
                className="artist-songs"
                key={all ? "all" : current}
                onTouchStart={(e) => (touch.current = e.touches[0])}
                onTouchEnd={(e) => {
                  const start = touch.current,
                    end = e.changedTouches[0];
                  if (!start || all) return;
                  const dx = start.clientX - end.clientX;
                  if (
                    Math.abs(dx) >
                    Math.max(45, Math.abs(start.clientY - end.clientY) * 1.5)
                  )
                    turn(Math.min(last, Math.max(0, current + Math.sign(dx))));
                }}
              >
                <Tracks
                  tracks={tracks}
                  offset={all ? 0 : current * 5}
                  paged={!all}
                />
              </div>
            </section>
          )}
          {sections.map(
            (items, i) =>
              items.length > 0 && (
                <section key={i}>
                  <h3>{i ? "Сборники и фиты" : "Альбомы"}</h3>
                  <div className="release-grid">
                    {items.map(({ key, files, date }) => (
                      <button
                        key={key}
                        onClick={(event) =>
                          openAlbum(
                            key,
                            event.currentTarget.querySelector<HTMLElement>(
                              ".cover",
                            ),
                          )
                        }
                      >
                        <Cover
                          t={files.find((t) => t.cover) ?? files[0]}
                          size={640}
                        />
                        <b>{files[0].album || "Без названия"}</b>
                        <small>
                          {[
                            date.slice(0, 4),
                            i
                              ? files[0].albumArtist || files[0].artist
                              : trackCount(files.length),
                          ]
                            .filter(Boolean)
                            .join(" · ")}
                        </small>
                      </button>
                    ))}
                  </div>
                </section>
              ),
          )}
          {!!similar.length && (
            <section>
              <h3 title="По звучанию в коллекции">Похожие исполнители</h3>
              <div className="release-grid related-artists">
                {similar.map((key) => {
                  const person = index.people.get(key)!;
                  return (
                    <button
                      key={key}
                      aria-label={person.name}
                      onClick={() => openArtist(key)}
                    >
                      <ArtistCover
                        size="card"
                        artist={key}
                        name={person.name}
                        tracks={person.tracks}
                      />
                      <b>{person.name}</b>
                    </button>
                  );
                })}
              </div>
            </section>
          )}
          {!!standalone.length && !!albums.length && (
            <section>
              <h3>Без альбома</h3>
              <Tracks tracks={standalone} close={close} />
            </section>
          )}
          {!!(compositions.length || p.joint.length || p.featured.length) && (
            <section>
              <TrackList
                title="Совместные треки"
                tracks={p.joint}
                close={close}
              />
              <TrackList title="В гостях" tracks={p.featured} close={close} />
              <TrackList
                title="Как композитор"
                tracks={compositions}
                close={close}
              />
            </section>
          )}
          {!!p.solo.length && (
            <section>
              <h3>Сольные работы участников</h3>
              {virtual(p.solo, ({ member, tracks }) => (
                <TrackList
                  key={member.key}
                  title={member.name}
                  tracks={tracks}
                  close={close}
                />
              ))}
            </section>
          )}
        </div>
        <div>
          {info && (
            <section>
              <h3>Об исполнителе</h3>
              <p>{info.details?.bio || info.description}</p>
              {info.details?.bio && info.article && (
                <small>
                  Авторы Википедии ·{" "}
                  <a
                    href="https://creativecommons.org/licenses/by-sa/4.0/"
                    target="_blank"
                    rel="noreferrer"
                  >
                    CC BY-SA 4.0
                  </a>
                </small>
              )}
              {!!info.members.length && !p.members.size && (
                <p>
                  Участники по данным Wikidata ·{" "}
                  {info.members.map((m) => m.name).join(", ")}
                </p>
              )}
              <div className="artist-links">
                {info.yandex && (
                  <a
                    href={"https://music.yandex.ru/artist/" + info.yandex}
                    target="_blank"
                    rel="noreferrer"
                  >
                    Яндекс Музыка ↗
                  </a>
                )}
                {info.article && (
                  <a
                    href={
                      "https://ru.wikipedia.org/wiki/" +
                      encodeURIComponent(info.article)
                    }
                    target="_blank"
                    rel="noreferrer"
                  >
                    Википедия ↗
                  </a>
                )}
                <a
                  href={"https://www.wikidata.org/wiki/" + info.id}
                  target="_blank"
                  rel="noreferrer"
                >
                  Wikidata ↗
                </a>
              </div>
            </section>
          )}
          {!!genres.length && (
            <section>
              <h3>Жанры</h3>
              {genres.slice(0, 5).join(" · ")}
            </section>
          )}
          {related("Состав группы", p.members)}
          {!meshOnly &&
            (gallery || tracks.some((t) => !t.origin && !t.meshVersion)) && (
              <ArtistPhotos
                artist={artist}
                name={p.name}
                api={api}
                gallery={gallery}
              />
            )}
          {related("Группы", p.bands)}
          {!!collaborations.length && (
            <section>
              <h3>Совместные работы</h3>
              {virtual(collaborations, ([key, files]) => (
                <div key={key} className="artist-partner">
                  <button onClick={() => openArtist(key)}>
                    {index.people.get(key)!.name} <ChevronRight size={15} />
                  </button>
                  <TrackList title="Общие треки" tracks={files} close={close} />
                </div>
              ))}
            </section>
          )}
          {related("Композиторы", p.composers)}

          {mb && (
            <a
              className="artist-mb"
              href={"https://musicbrainz.org/artist/" + mb}
              target="_blank"
              rel="noreferrer"
            >
              Открыть в MusicBrainz ↗
            </a>
          )}
        </div>
      </div>
      {p.name && (
        <div className="artist-discover">
          <Button
            variant="light"
            leftSection={<Globe size={16} />}
            disabled={!searchable(p.name)}
            onClick={() => discover(p.name)}
          >
            Искать в SiftMesh
          </Button>
          <p>
            {searchable(p.name)
              ? "Найти недостающие релизы и новых артистов. В сеть уйдёт только имя. Поиск по карточкам участников зависит от ваших настроек."
              : "Для поиска по имени нужны от двух букв или цифр и не более 12 слов и 192 байтов."}
          </p>
        </div>
      )}
      {p.name && (
        <ArtistCatalog
          meshOnly={meshOnly}
          onCatalog={onCatalog}
          api={api}
          name={p.name}
          local={tracks.filter((t) => !t.meshVersion)}
          close={close}
        />
      )}
    </article>
  );
}
