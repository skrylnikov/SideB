import { useEffect, useMemo, useState } from "react";
import { Button } from "@mantine/core";
import { start, playCommunity, type Track } from "./player";
import {
  catalogAlbums,
  searchMesh,
  searchable,
  type ResponseSet,
  type SearchConfig,
} from "./discoverReleases";
import { EmbeatCredit } from "./Embeat";
import { time } from "./Cover";

type Props = {
  name: string;
  meshOnly?: boolean;
  onCatalog?: (result: ResponseSet) => void;
  local: Track[];
  close: () => void;
  api: Parameters<typeof searchMesh>[0];
};
function Edition({
  album,
  close,
  check,
  busy,
  distinguish,
}: {
  album: ReturnType<typeof catalogAlbums>[number];
  close: () => void;
  check?: (album: string) => void;
  busy: boolean;
  distinguish: boolean;
}) {
  const [expanded, expand] = useState(false);
  const { songs } = album;
  const downloaded = songs.filter((s) => s.local).length;
  const network = songs.filter((s) => !s.local && s.network).length;
  return (
    <details
      className="artist-list"
      onToggle={(e) => expand(e.currentTarget.open)}
    >
      <summary>
        {album.album || "Без альбома"}{" "}
        <span>
          {[
            album.year,
            distinguish && album.artistId,
            "Треков " + songs.length,
            downloaded && "скачано " + downloaded,
            network && "в сети " + network,
          ]
            .filter(Boolean)
            .join(" · ")}
        </span>
      </summary>
      {expanded && (
        <>
          {songs.map((s, i) => {
            const play = s.local || s.network;
            return (
              <div key={i} className="artist-row catalog-song">
                <span>
                  <b>{s.title}</b>
                  {!!s.duration && <small> · {time(s.duration)}</small>}
                </span>
                {play ? (
                  <Button
                    size="compact-xs"
                    color={s.local ? "teal" : "blue"}
                    variant="light"
                    onClick={() => {
                      if (s.local) start([s.local]);
                      else playCommunity(play);
                      close();
                    }}
                  >
                    {s.local ? "Скачан" : "Доступен в сети"}
                  </Button>
                ) : (
                  <small>Нет трека</small>
                )}
              </div>
            );
          })}
          {check && album.album && (
            <Button
              variant="subtle"
              disabled={busy}
              onClick={() => check(album.album)}
            >
              Проверить альбом в SiftMesh
            </Button>
          )}
        </>
      )}
    </details>
  );
}
export function ArtistCatalog({
  name,
  local,
  close,
  api,
  onCatalog,
  meshOnly,
}: Props) {
  const [catalog, set] = useState<Parameters<typeof catalogAlbums>[2]>([]);
  const [entries, merge] = useState<ResponseSet["entries"]>([]);
  const [status, report] = useState(meshOnly ? "" : "Загружаем каталог…");
  const [network, notice] = useState("");
  const [config, enable] = useState<SearchConfig>();
  const [busy, working] = useState(false);
  const [request, query] = useState({ album: "" });
  useEffect(() => {
    const c = new AbortController();
    if (!meshOnly)
      api("catalog/artist", { artist: name }, c.signal)
        .then((data) => {
          set(data.tracks);
          report(
            data.configured ? "" : "Локальный каталог Embeat не подключён.",
          );
        })
        .catch(() => report("Не удалось открыть каталог Embeat."));
    api("siftmesh/community", undefined, c.signal)
      .then((cfg) => {
        if (cfg.receive && searchable(name)) enable(cfg);
        else notice("Сетевой поиск по исполнителю отключён или недоступен.");
      })
      .catch(() => notice("Сеть не проверена."));
    return () => c.abort();
  }, [api, name, meshOnly]);
  useEffect(() => {
    if (!config) return;
    const c = new AbortController();
    working(true);
    searchMesh(api, { artist: name, album: request.album }, c.signal, config)
      .then((result) => {
        if (c.signal.aborted) return;
        if (!request.album) onCatalog?.(result);
        if (result.received)
          merge((prev) =>
            request.album
              ? [
                  ...prev.filter((e) => e.card.album !== request.album),
                  ...result.entries,
                ]
              : result.entries,
          );
        notice(result.warnings.join(" "));
      })
      .catch(() => {
        if (!c.signal.aborted) notice("Сеть не проверена.");
      })
      .finally(() => {
        if (!c.signal.aborted) working(false);
      });
    return () => c.abort();
  }, [api, config, name, request]);
  const albums = useMemo(
    () => catalogAlbums(name, local, catalog, entries),
    [name, local, catalog, entries],
  );
  const distinguish = new Set(catalog.map((t) => t.artistId)).size > 1;
  return (
    <section className="artist-catalog">
      <h3>
        Дискография · {albums.length} изд. ·{" "}
        {albums.reduce((n, a) => n + a.songs.length, 0)} треков
      </h3>
      <small role="status">
        {status} {busy ? "Проверяем SiftMesh…" : network} «Нет трека» — нет
        файла и подтверждённой раздачи в ответах.
      </small>
      {distinguish && (
        <p>Найдены тёзки. У изданий указан ID исполнителя Spotify.</p>
      )}
      {config && (
        <Button
          size="compact-xs"
          variant="subtle"
          disabled={busy}
          onClick={() => query({ album: "" })}
        >
          Обновить доступность
        </Button>
      )}
      {catalog.length > 0 && <EmbeatCredit />}
      {!albums.length && !busy && !status && <p>Записей не найдено</p>}
      {albums.map((album) => (
        <Edition
          key={album.id}
          album={album}
          close={close}
          busy={busy}
          distinguish={distinguish}
          check={
            config && searchable(name + " " + album.album)
              ? (album) => query({ album })
              : undefined
          }
        />
      ))}
    </section>
  );
}
