import { useState, useEffect, useRef, useMemo, Fragment } from "react";
import {
  type Track,
  networkAvailable,
  albumShares,
  library,
  queue,
  index,
  taste,
  playableById,
  wave,
  pinned,
  albumKey,
  playing,
  tune,
  shuffle,
  playIntent,
  start,
  editQueue,
  toggle,
} from "./player";
import { useStore } from "@nanostores/react";
import { scan, run, api, refresh } from "./api";
import type { DetailPage } from "./LibraryDetails";
import {
  Details,
  History,
  GlobalSearch,
  SiftMesh,
  AlbumMatch,
} from "./screens";
import { indexTracks, orderTracks, collator, albumArtist } from "./collection";
import { performers, trackCount } from "./discography";
import { identity } from "./wave";
import {
  albumState,
  CatalogPreferences,
  reviewDetails,
  pathSummary,
  sourceNames,
  sourceOf,
  checkReasons,
  Edit,
} from "./Metadata";
import { SleepMenu, Connect, QueueMenu } from "./QueueControls";
import {
  ListPlus,
  Search,
  X,
  Globe,
  RefreshCw,
  Radio,
  Shuffle,
  ArrowDownWideNarrow,
  LayoutGrid,
  List,
  Disc3,
  Play,
  Ellipsis,
  ChevronRight,
  Clock3,
  Pause,
  GripVertical,
  ArrowUp,
  ArrowDown,
} from "lucide-react";
import { TextInput, Button, Menu, Modal } from "@mantine/core";
import { WavePanel } from "./WavePanel";
import { Mosaic, AddToList, Playlists } from "./Playlists";
import { virtual } from "./Virtual";
import { ArtistCover } from "./ArtistPhotos";
import { Cover, time } from "./Cover";
import { HomeShelves } from "./Home";
import { chain, Favorite } from "./TrackActions";
import { preview } from "./RadioPreview";

export function Collection({
  group,
  changeGroup,
  upNext = false,
  review = false,
}: {
  group: string;
  changeGroup: (next: string) => void;
  upNext?: boolean;
  review?: boolean;
}) {
  const [adding, add] = useState<Track[] | null>(null);
  const network = useStore(networkAvailable);
  const shares = useStore(albumShares);
  const tracks = useStore(library),
    status = useStore(scan),
    q = useStore(queue),
    i = useStore(index);
  const [query, set] = useState(""),
    [album, matching] = useState<Track[] | null>(null),
    [edit, editing] = useState<Track | null>(null);
  const [searchId, search] = useState(0);
  const [selectedList, selectList] = useState<number>();
  const global = group === "Результаты" && !upNext && !review;
  function submit() {
    if (!query.trim() || review || upNext) return;
    changeGroup("Результаты");
    search((n) => n + 1);
  }
  const [sort, sortBy] = useState("default");
  const [asList, setList] = useState(
    () => localStorage.getItem("sideb.libraryList") === "true",
  );
  useEffect(() => {
    localStorage.setItem("sideb.libraryList", String(asList));
  }, [asList]);
  const artists = group === "Исполнители";
  const albums = group === "Альбомы";
  const favoriteSongs = group === "Любимые";
  const songs = group === "Треки" || group === "Поиск" || favoriteSongs;
  const browsing = !upNext && !review && (artists || albums || songs);
  const profile = useStore(taste);
  const searchField = useRef<HTMLInputElement>(null);
  useEffect(() => {
    sortBy("default");
    if (group === "Главная") set("");
    if (group !== "Плейлисты") selectList(undefined);
    if (group === "Поиск") searchField.current?.focus({ preventScroll: true });
  }, [group]);
  const [candidate, setCandidate] = useState("");
  useEffect(() => {
    if (upNext) return;
    if (group === "SiftMesh") {
      if (!location.hash.startsWith("#siftmesh-"))
        history.replaceState(null, "", "#siftmesh");
    } else if (location.hash.startsWith("#siftmesh")) {
      history.replaceState(null, "", location.pathname + location.search);
    }
  }, [group, upNext]);
  const [details, view] = useState<DetailPage | null>(null);
  const home = !upNext && group === "Главная";
  const recent = useMemo(() => {
    if (!home) return [];
    return [...tracks].sort((a, b) => (b.added ?? 0) - (a.added ?? 0));
  }, [tracks, home]);
  const needsOrder =
    !upNext && (global || songs || artists || albums || group === "Плейлисты");
  const ordered = useMemo(
    () => (needsOrder ? orderTracks(tracks) : []),
    [tracks, needsOrder],
  );
  const term = query.trim().toLowerCase();
  const searching = !!term;
  const searchTracks = useMemo(
    () => (searching ? indexTracks(ordered) : undefined),
    [ordered, searching],
  );
  const sorted = useMemo(
    () => (searchTracks ? searchTracks(term, global) : ordered),
    [ordered, searchTracks, term, global],
  );
  const byId = useStore(playableById);
  const mode = useStore(wave);
  const fixed = useStore(pinned);
  const drag = useRef<number | null>(null);
  const { positions, rows } = useMemo(() => {
    if (!upNext) {
      let rows = home ? recent.slice(0, 8) : sorted;
      if (favoriteSongs) rows = rows.filter((t) => profile[identity(t)]?.liked);
      if (songs && sort !== "default")
        rows = [...rows].sort((a, b) =>
          sort === "recent"
            ? (b.added ?? 0) - (a.added ?? 0)
            : collator.compare(
                sort === "artist" ? a.artist : a.title,
                sort === "artist" ? b.artist : b.title,
              ),
        );
      return { positions: [], rows };
    }
    const positions = q.flatMap((id, n) => (byId.has(id) ? [n] : []));
    return { positions, rows: positions.map((n) => byId.get(q[n])!) };
  }, [
    upNext,
    home,
    recent,
    sorted,
    byId,
    q,
    songs,
    favoriteSongs,
    profile,
    sort,
  ]);
  const end = mode ? i + 1 + fixed : q.length;
  function openAlbum(track: Track, sharing = false) {
    if (track.meshVersion) return view({ list: [track], artist: "" });
    const key = albumKey(track);
    const list = orderTracks(tracks.filter((t) => albumKey(t) === key));
    if (list.length) view({ list, artist: "", sharing });
  }
  const { groups, artistNames } = useMemo(() => {
    const groups = new Map<string, Track[]>();
    const artistNames = new Map<string, string>();
    if ((group === "Альбомы" || group === "Исполнители") && !upNext)
      for (const t of ordered) {
        const keys =
          group === "Альбомы"
            ? [albumKey(t)]
            : performers(t).map((c) => {
                if (!artistNames.has(c.key))
                  artistNames.set(c.key, c.name || "Без исполнителя");
                return c.key;
              });
        for (const key of keys) {
          if (!groups.has(key)) groups.set(key, []);
          groups.get(key)!.push(t);
        }
      }
    return { groups: [...groups], artistNames };
  }, [ordered, group, upNext]);
  const { visible, reviewKeys } = useMemo(() => {
    const hits =
      searching && groups.length ? new Set(sorted.map((t) => t.id)) : null;
    const matched = hits
      ? groups.filter(([, list]) => list.some((t) => hits.has(t.id)))
      : groups;
    const reviewKeys = new Set(
      (review ? matched : [])
        .filter(([, list]) =>
          [
            "Не найдено",
            "Нужна проверка",
            "Мало данных",
            "Ждём повторного поиска",
            "Привязана часть треков",
          ].includes(albumState(list)),
        )
        .map(([k]) => k),
    );
    const visible = matched.filter(
      ([key]) => group !== "Альбомы" || !review || reviewKeys.has(key),
    );
    if (artists)
      visible.sort(
        ([ka, a], [kb, b]) =>
          (sort === "count" && b.length - a.length) ||
          collator.compare(artistNames.get(ka)!, artistNames.get(kb)!),
      );
    if (albums && sort === "artist")
      visible.sort(([, a], [, b]) =>
        collator.compare(albumArtist(a[0]), albumArtist(b[0])),
      );
    if (albums && sort === "year")
      visible.sort(([, a], [, b]) =>
        collator.compare(b[0].date ?? "", a[0].date ?? ""),
      );
    return { visible, reviewKeys };
  }, [
    groups,
    artistNames,
    sorted,
    searching,
    review,
    group,
    artists,
    albums,
    sort,
  ]);
  const count = artists || albums ? visible.length : rows.length;
  const on = useStore(playing);
  return (
    <>
      {upNext ? (
        <>
          <div className="queue-heading">
            <h1>Очередь</h1>
            <SleepMenu />
          </div>
          <Connect />
          {!!rows.length && (
            <button
              onClick={() =>
                add(mode ? rows.filter((_, n) => positions[n] <= i) : rows)
              }
            >
              <ListPlus size={18} />
              {mode ? "Сохранить сессию волны" : "Сохранить очередь"}
            </button>
          )}
          {mode && (
            <p>
              Волна ·{" "}
              {fixed
                ? "Сначала сыграют добавленные вручную треки, затем волна продолжится."
                : "Продолжение подбирается автоматически."}
            </p>
          )}
        </>
      ) : (
        <>
          {group !== "Статистика" && (!home || !tracks.length) && (
            <div className="top">
              <TextInput
                ref={searchField}
                leftSection={<Search size={18} />}
                placeholder="Поиск по библиотеке"
                aria-label="Поиск по библиотеке"
                rightSection={
                  query && (
                    <button
                      aria-label="Очистить поиск"
                      onClick={() => {
                        set("");
                        if (global) changeGroup("Поиск");
                      }}
                    >
                      <X size={17} />
                    </button>
                  )
                }
                rightSectionPointerEvents="all"
                onKeyDown={(e) => {
                  if (e.key === "Enter" && !e.nativeEvent.isComposing) submit();
                }}
                value={query}
                onChange={(e) => {
                  set(e.target.value);
                  if (global || home) changeGroup("Поиск");
                }}
              />
              {!review && (
                <button
                  aria-label="Найти"
                  disabled={!query.trim()}
                  onClick={submit}
                >
                  <Globe size={17} />
                  Найти
                </button>
              )}
              <button
                aria-label={status === "running" ? "Сканирование" : "Обновить"}
                title={status}
                disabled={status === "running"}
                onClick={() =>
                  run(async () => {
                    await api("scan", {});
                    await refresh();
                  })
                }
              >
                <RefreshCw size={17} />
                {status === "running" ? "Сканирование" : "Обновить"}
              </button>
            </div>
          )}
          {!home &&
            group !== "Статистика" &&
            !review &&
            query.trim() &&
            !global && (
              <small className="search-note">
                Enter · Медиатека и SiftMesh. В SiftMesh участникам видны текст
                запроса и IP.
              </small>
            )}
          {review && (
            <h1 className="page-title">
              Проверка метаданных · {reviewKeys.size}
            </h1>
          )}
          {home && <WavePanel openAlbum={(track) => openAlbum(track, true)} />}
          {review && (
            <div className="catalog-tools">
              <CatalogPreferences />
            </div>
          )}
          {browsing && (
            <div className="browse-head">
              {favoriteSongs && !!rows.length && <Mosaic tracks={rows} />}
              <h1>
                {group} <span>{count.toLocaleString("ru")}</span>
              </h1>
              {favoriteSongs && !!rows.length && (
                <button
                  className="mix"
                  onClick={() =>
                    tune(
                      "Для меня",
                      false,
                      rows[Math.floor(Math.random() * rows.length)],
                    )
                  }
                >
                  <Radio size={16} />
                  Волна по любимым
                </button>
              )}
              {songs && !!rows.length && (
                <button className="mix" onClick={() => shuffle(rows)}>
                  <Shuffle size={16} /> Перемешать
                </button>
              )}
              <label className="sort">
                <ArrowDownWideNarrow size={17} />
                <select
                  aria-label="Сортировка"
                  value={sort}
                  onChange={(e) => sortBy(e.target.value)}
                >
                  <option value="default">
                    {artists
                      ? "По имени"
                      : albums
                        ? "По названию"
                        : "По альбому"}
                  </option>
                  {artists ? (
                    <option value="count">По числу треков</option>
                  ) : (
                    <>
                      <option value="artist">По исполнителю</option>
                      {albums ? (
                        <option value="year">По году выпуска</option>
                      ) : (
                        <>
                          <option value="title">По названию</option>
                          <option value="recent">Сначала новые</option>
                        </>
                      )}
                    </>
                  )}
                </select>
              </label>
              {(artists || albums) && (
                <div className="view-mode">
                  <button
                    aria-label="Сетка"
                    aria-pressed={!asList}
                    onClick={() => setList(false)}
                  >
                    <LayoutGrid size={17} />
                  </button>
                  <button
                    aria-label="Список"
                    aria-pressed={asList}
                    onClick={() => setList(true)}
                  >
                    <List size={19} />
                  </button>
                </div>
              )}
            </div>
          )}
          {(artists || (group === "Треки" && !rows.length)) && query.trim() && (
            <Button
              mb="md"
              variant="light"
              onClick={() =>
                view({ list: [], artist: "catalog:" + query.trim() })
              }
            >
              Открыть дискографию «{query.trim()}»
            </Button>
          )}
        </>
      )}
      {adding && (
        <AddToList tracks={adding} api={api} close={() => add(null)} />
      )}
      {global ? (
        <GlobalSearch
          key={searchId}
          query={query.trim()}
          tracks={sorted}
          view={(page) => view({ ...page, meshOnly: true })}
          openAlbum={openAlbum}
          playlist={(id) => {
            selectList(id);
            set("");
            changeGroup("Плейлисты");
          }}
        />
      ) : group === "Плейлисты" && !upNext ? (
        <Playlists
          api={api}
          tracks={ordered}
          query={query}
          initial={selectedList}
        />
      ) : (group === "История" || group === "Статистика") && !upNext ? (
        <History api={api} query={query} report={group === "Статистика"} />
      ) : group === "SiftMesh" && !upNext ? (
        <SiftMesh
          api={api}
          refresh={refresh}
          filter={query}
          add={(track) => add([track])}
          edit={editing}
        />
      ) : !rows.length ? (
        <div className="empty">
          <Disc3 size={38} />
          <h3>
            {upNext
              ? "Очередь пуста"
              : favoriteSongs && !term
                ? "Нажмите на сердце рядом с треком"
                : tracks.length
                  ? "Ничего не найдено"
                  : status === "running"
                    ? "Ищем музыку…"
                    : "Добавьте музыку"}
          </h3>
          {!upNext && !tracks.length && (
            <p>
              Поместите MP3, FLAC или M4A в папку библиотеки и нажмите
              «Обновить».
              <br />
              {status}
            </p>
          )}
        </div>
      ) : review ? (
        <>
          {!visible.length && <p>Нет альбомов для проверки</p>}
          {virtual(visible, ([key, list]) => {
            const first = list[0];
            const details = reviewDetails(list);
            const linked = list.find((t) => t.release)?.release;
            return (
              <article className="topic" key={key}>
                <h3>
                  {first.groupArtist ||
                    first.albumArtist ||
                    first.artist ||
                    "Без исполнителя"}{" "}
                  — {first.album || first.title} · {list.length} тр.
                </h3>
                <p>
                  {albumState(list)}
                  {!first.album
                    ? " · Не указан альбом"
                    : !(first.albumArtist || first.artist)
                      ? " · Не указан исполнитель"
                      : ""}
                </p>
                {pathSummary(list)}
                {linked && (
                  <button
                    className="result"
                    onClick={() => {
                      setCandidate(linked);
                      matching(list);
                    }}
                  >
                    Сверить с привязанным изданием ·{" "}
                    {sourceNames[sourceOf(linked)]}
                  </button>
                )}
                {details.map((d, i) => (
                  <div key={i}>
                    <small>
                      {d.source && sourceNames[d.source] + " · "}
                      {checkReasons[d.reason] || d.reason} {d.error}
                    </small>
                    {d.choices?.map((e) => (
                      <button
                        className="result"
                        key={e.release}
                        onClick={() => {
                          setCandidate(e.release);
                          matching(list);
                        }}
                      >
                        Сверить · {e.albumArtist} — {e.album} {e.date}{" "}
                        {e.count ? " · " + e.count + " тр." : ""}
                        <small>
                          {[
                            e.country,
                            e.label,
                            e.release.startsWith("lastfm:")
                              ? ""
                              : e.release.split(":").at(-1)?.slice(0, 8),
                          ]
                            .filter(Boolean)
                            .join(" · ")}
                        </small>
                      </button>
                    ))}
                  </div>
                ))}
                <Button
                  mt="sm"
                  variant="default"
                  onClick={() => {
                    setCandidate("");
                    matching(list);
                  }}
                >
                  Поиск по каталогам
                </Button>
              </article>
            );
          })}
        </>
      ) : !upNext && (albums || artists) ? (
        <div
          className={
            (artists ? "artists" : "albums") + (asList ? " as-list" : "")
          }
        >
          {!visible.length && (
            <p>
              {artists ? "В коллекции исполнителей не найдено" : "Нет альбомов"}
            </p>
          )}
          {virtual(
            visible,
            ([key, list]) => {
              const first = list[0];
              const title = artists
                ? artistNames.get(key)!
                : first.album || "Без альбома";
              const caption = artists
                ? trackCount(list.length)
                : [albumArtist(first), first.date?.slice(0, 4)]
                    .filter(Boolean)
                    .join(" · ");
              const open = () => view({ list, artist: artists ? key : "" });
              return (
                <div className="card" key={key}>
                  <button className="card-open" title={title} onClick={open}>
                    {artists ? (
                      <ArtistCover
                        size={asList ? "thumb" : "card"}
                        artist={key}
                        name={title}
                        tracks={list}
                      />
                    ) : (
                      <Cover
                        t={list.find((t) => t.cover) ?? first}
                        size={asList ? 128 : 640}
                      />
                    )}
                    <span>
                      <b>{title}</b>
                      <small title={caption}>{caption}</small>
                    </span>
                  </button>
                  <button
                    className="quick-play"
                    aria-label={"Слушать «" + title + "»"}
                    {...playIntent(first)}
                    onClick={() => start(list)}
                  >
                    <Play size={18} fill="currentColor" />
                  </button>
                  {albums && (
                    <Menu position="bottom-end">
                      <Menu.Target>
                        <button
                          className="card-menu"
                          aria-label={"Действия с альбомом «" + title + "»"}
                        >
                          <Ellipsis size={19} />
                        </button>
                      </Menu.Target>
                      <Menu.Dropdown>
                        <Menu.Label>
                          {trackCount(list.length)} · {albumState(list)}
                        </Menu.Label>
                        <Menu.Item onClick={open}>Треклист</Menu.Item>
                        <Menu.Item onClick={() => add(list)}>
                          В плейлист
                        </Menu.Item>
                        <Menu.Item onClick={() => matching(list)}>
                          Сопоставить
                        </Menu.Item>
                        {network !== false && (
                          <Menu.Item
                            leftSection={<Globe size={15} />}
                            onClick={() =>
                              view({ list, artist: "", sharing: true })
                            }
                          >
                            {shares[first.id] ||
                            first.aliases?.some((id) => shares[id])
                              ? "Моя раздача"
                              : "Опубликовать"}
                          </Menu.Item>
                        )}
                      </Menu.Dropdown>
                    </Menu>
                  )}
                </div>
              );
            },
            !asList,
          )}
        </div>
      ) : (
        <>
          {home && (
            <>
              <HomeShelves
                api={api}
                recent={recent}
                openAlbum={openAlbum}
                openArtist={(artist, list) => view({ artist, list })}
                changeGroup={changeGroup}
              />
              <div className="home-heading">
                <h2>
                  {recent[0]?.added ? "Последние треки" : "Треки из библиотеки"}
                </h2>
                <button onClick={() => changeGroup("Треки")}>
                  Все треки · {tracks.length} <ChevronRight size={15} />
                </button>
              </div>
            </>
          )}
          <div className="row labels">
            <span>Название</span>
            <span>Альбом</span>
            <span>Формат</span>
            <Clock3 size={15} />
          </div>
          {virtual(rows, (t, n) => {
            const pos = positions[n];
            const active = upNext ? i === pos : q[i] === t.id;
            const editable = upNext && pos > i && pos < end;
            return (
              <Fragment key={upNext ? pos : t.id}>
                {upNext &&
                  (pos === i || pos === i + 1 || (mode && pos === end)) && (
                    <h3 className="queue-part">
                      {pos === i
                        ? on
                          ? "Сейчас играет"
                          : "На паузе"
                        : mode && pos === end
                          ? "Дальше · Моя волна"
                          : "Далее"}
                    </h3>
                  )}
                <div
                  onDragOver={
                    editable
                      ? (e) => {
                          if (drag.current !== null) e.preventDefault();
                        }
                      : undefined
                  }
                  onDrop={
                    editable
                      ? (e) => {
                          e.preventDefault();
                          if (drag.current !== null)
                            editQueue(drag.current, pos);
                          drag.current = null;
                        }
                      : undefined
                  }
                  className={
                    "row " +
                    (editable ? "editable " : "") +
                    (active ? "active" : "")
                  }
                >
                  <div className="track-info">
                    <button
                      className="flex"
                      title={t.title}
                      {...playIntent(t)}
                      onClick={() => (active ? toggle() : start(rows, n))}
                    >
                      <Cover t={t} />
                      <span className="track-play">
                        {active && on ? (
                          <Pause size={16} fill="currentColor" />
                        ) : (
                          <Play size={16} fill="currentColor" />
                        )}
                      </span>
                      <b>{t.title || "Без названия"}</b>
                    </button>
                    <small>
                      {!t.artist
                        ? t.artist || "Без исполнителя"
                        : performers(t).map((c, k) => (
                            <span key={c.key}>
                              {k > 0 &&
                                (c.role === "featured" ? " feat. " : ", ")}
                              <button
                                onClick={() =>
                                  view({ artist: c.key, list: [t] })
                                }
                              >
                                {c.name}
                              </button>
                            </span>
                          ))}
                    </small>
                  </div>
                  {t.album ? (
                    <button
                      className="album-link"
                      title={t.album}
                      onClick={() => openAlbum(t)}
                    >
                      {t.album}
                    </button>
                  ) : (
                    <span>{t.album || "—"}</span>
                  )}
                  <span title={t.lineage && chain(t.lineage)}>
                    {t.format.toUpperCase()}
                  </span>
                  <small>
                    {t.origin && !t.duration ? "—" : time(t.duration)}
                  </small>
                  {editable ? (
                    <div className="queue-actions">
                      <span
                        draggable
                        onDragStart={(e) => {
                          drag.current = pos;
                          e.dataTransfer.setData("text/plain", String(pos));
                        }}
                        onDragEnd={() => (drag.current = null)}
                      >
                        <GripVertical size={17} />
                      </span>
                      <button
                        aria-label="Поднять"
                        disabled={!(positions[n - 1] > i)}
                        onClick={() => editQueue(pos, positions[n - 1])}
                      >
                        <ArrowUp size={17} />
                      </button>
                      <button
                        aria-label="Опустить"
                        disabled={!(positions[n + 1] < end)}
                        onClick={() => editQueue(pos, positions[n + 1])}
                      >
                        <ArrowDown size={17} />
                      </button>
                      <button
                        aria-label="Удалить из очереди"
                        onClick={() => editQueue(pos)}
                      >
                        <X size={17} />
                      </button>
                    </div>
                  ) : t.origin ? (
                    <small className="track-source">{t.origin}</small>
                  ) : (
                    <>
                      <Favorite track={t} />
                      {!upNext && <QueueMenu track={t} add={add} />}
                      <Menu position="bottom-end">
                        <Menu.Target>
                          <button
                            aria-label={"Действия с треком «" + t.title + "»"}
                          >
                            <Ellipsis size={19} />
                          </button>
                        </Menu.Target>
                        <Menu.Dropdown>
                          {t.album && (
                            <Menu.Item onClick={() => openAlbum(t)}>
                              Открыть альбом
                            </Menu.Item>
                          )}
                          <Menu.Item
                            leftSection={<Radio size={16} />}
                            onClick={() => preview(t)}
                          >
                            Радио по треку
                          </Menu.Item>
                          <Menu.Item onClick={() => editing(t)}>
                            Изменить
                          </Menu.Item>
                        </Menu.Dropdown>
                      </Menu>
                    </>
                  )}
                </div>
              </Fragment>
            );
          })}
        </>
      )}
      {details && <Details initial={details} close={() => view(null)} />}
      <Modal
        opened={!!album}
        onClose={() => matching(null)}
        title="Сопоставление альбома"
        size="min(960px, 100%)"
        xOffset="2vw"
      >
        {album && (
          <AlbumMatch
            initialRelease={candidate}
            files={album}
            close={() => matching(null)}
          />
        )}
      </Modal>
      <Modal
        opened={!!edit}
        onClose={() => editing(null)}
        title="Метаданные"
        centered
      >
        {edit && (
          <Edit key={edit.id} track={edit} close={() => editing(null)} />
        )}
      </Modal>
    </>
  );
}
