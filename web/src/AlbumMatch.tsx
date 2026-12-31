import { type Track } from "./player";
import { useState, useEffect } from "react";
import { type CatalogStatus, sourceOf, sourceNames } from "./Metadata";
import { run, api, refresh } from "./api";
import { type Edition, suggest } from "./matching";
import { TextInput, Button } from "@mantine/core";
import { virtual } from "./Virtual";
import { ArrowLeft, CircleCheck, CircleMinus, ChevronDown } from "lucide-react";
import { time } from "./Cover";

export default function AlbumMatch({
  files,
  close,
  initialRelease,
}: {
  initialRelease: string;
  files: Track[];
  close: () => void;
}) {
  const [catalog, setCatalog] = useState<CatalogStatus>();
  const [source, chooseSource] = useState("auto");
  useEffect(() => {
    run(async () => setCatalog(await api("enrichment")));
    if (initialRelease) lookup(initialRelease);
  }, []);
  const first = files[0];
  const [query, setQuery] = useState(first.album);
  const [artist, setArtist] = useState(
    first.groupArtist || first.albumArtist || first.artist,
  );
  const quote = (s: string) => JSON.stringify(s.trim());
  const search = [
    artist.trim() && "artist:" + quote(artist),
    query.trim() && "release:" + quote(query),
  ]
    .filter(Boolean)
    .join(" AND ");
  const [items, setItems] = useState<Edition[] | null>(null);
  const [selected, select] = useState<Edition | null>(null);
  const [choices, setChoices] = useState<number[]>([]);
  const [onlySkipped, showSkipped] = useState(false);
  const [busy, loading] = useState(false);
  const [error, fail] = useState("");
  async function perform(fn: () => Promise<void>) {
    loading(true);
    fail("");
    try {
      await fn();
    } catch (e) {
      fail(e instanceof Error ? e.message : "Ошибка загрузки");
    } finally {
      loading(false);
    }
  }
  function lookup(id: string) {
    perform(async () => {
      const [edition] = await api(
        "search/release?source=" +
          sourceOf(id) +
          "&q=" +
          encodeURIComponent(id),
      );
      if (edition && edition.release !== id)
        throw Error("Источник вернул другое издание");
      if (!edition?.tracks.length) throw Error("У издания нет треклиста");
      select(edition);
      showSkipped(false);
      setChoices(suggest(files, edition));
    });
  }
  const count = choices.filter((i) => i >= 0).length;
  const skipped = files.length - count;
  const used = new Set(choices);
  const rows = choices
    .map((_, i) => i)
    .filter((i) => !onlySkipped || choices[i] < 0);
  return (
    <>
      {!selected ? (
        <>
          <h3>
            {first.album || "Без альбома"} · {files.length} тр.
          </h3>
          {error && <p role="alert">{error}</p>}
          <label>
            Источник{" "}
            <select
              aria-label="Источник метаданных"
              disabled={busy}
              value={source}
              onChange={(e) => {
                chooseSource(e.target.value);
                setItems(null);
                fail("");
              }}
            >
              <option value="auto">Автоматически</option>
              {catalog?.sources.map((name) => (
                <option key={name} value={name}>
                  {sourceNames[name]}
                </option>
              ))}
            </select>
          </label>
          <form
            className="flex"
            onSubmit={(e) => {
              e.preventDefault();
              perform(async () => {
                setItems(null);
                const sources =
                  source === "auto"
                    ? (catalog?.sources.filter(
                        (n) => !catalog.paused.includes(n),
                      ) ?? ["musicbrainz"])
                    : [source];
                let unavailable = 0;
                for (const name of sources) {
                  const term =
                    name === "musicbrainz"
                      ? search
                      : JSON.stringify([artist.trim(), query.trim()]);
                  try {
                    const matches = await api(
                      "search/releases?source=" +
                        name +
                        "&q=" +
                        encodeURIComponent(term),
                    );
                    if (matches.length) {
                      setItems(matches);
                      return;
                    }
                  } catch {
                    unavailable++;
                  }
                }
                if (unavailable || !sources.length)
                  throw Error(
                    "Часть источников недоступна. Совпадений пока нет.",
                  );
                setItems([]);
              });
            }}
          >
            <TextInput
              placeholder="Исполнитель"
              aria-label="Исполнитель"
              value={artist}
              onChange={(e) => setArtist(e.target.value)}
            />
            <TextInput
              placeholder="Альбом"
              aria-label="Альбом"
              value={query}
              onChange={(e) => setQuery(e.target.value)}
            />
            <Button type="submit" disabled={!search} loading={busy}>
              Найти
            </Button>
          </form>
          {first.release && (
            <button
              className="result"
              disabled={busy}
              onClick={() => lookup(first.release)}
            >
              Загрузить по ID издания
            </button>
          )}
          {items?.length === 0 && <p>Издания не найдены</p>}
          {virtual(items ?? [], (e) => (
            <button
              className="result"
              disabled={busy}
              key={e.release}
              onClick={() => lookup(e.release)}
            >
              {e.albumArtist} — {e.album}
              <small>
                {[
                  e.date,
                  e.country,
                  e.label,
                  e.count + " тр.",
                  sourceNames[sourceOf(e.release)],
                  e.release.startsWith("lastfm:")
                    ? ""
                    : e.release.split(":").at(-1)?.slice(0, 8),
                ]
                  .filter(Boolean)
                  .join(" · ")}
              </small>
            </button>
          ))}
        </>
      ) : (
        <div className="match-review">
          <div className="match-toolbar">
            <button
              disabled={busy}
              onClick={() => {
                select(null);
                fail("");
              }}
            >
              <ArrowLeft size={16} /> Другие издания
            </button>
            <div
              className="match-filter"
              role="group"
              aria-label="Показать треки"
            >
              <button
                aria-pressed={!onlySkipped}
                onClick={() => showSkipped(false)}
              >
                Все · {files.length}
              </button>
              <button
                aria-pressed={onlySkipped}
                disabled={!skipped && !onlySkipped}
                onClick={() => showSkipped(true)}
              >
                Пропущено · {skipped}
              </button>
            </div>
          </div>
          <div className="match-head">
            <div>
              <small>В библиотеке</small>
              <strong>{first.album || "Без альбома"}</strong>
            </div>
            <div>
              <small>
                {sourceNames[sourceOf(selected.release)]} ·{" "}
                {selected.tracks.length} тр.
              </small>
              <strong>
                {selected.albumArtist} — {selected.album} {selected.date}
              </strong>
            </div>
          </div>
          <div className="tracklist match-list" key={String(onlySkipped)}>
            {!rows.length && <p role="status">Все треки сопоставлены</p>}
            {virtual(rows, (i) => {
              const f = files[i];
              const match = selected.tracks[choices[i]];
              return (
                <div className={match ? "pair" : "pair skipped"} key={f.id}>
                  <div className="match-track">
                    <span>{f.track?.split("/")[0] || i + 1}</span>
                    <div>
                      <strong>{f.title}</strong>
                      <small>
                        {f.artist}
                        {f.source === "manual" && " · ручная правка"}
                      </small>
                    </div>
                    <span>{time(f.duration)}</span>
                  </div>
                  <div className="match-choice">
                    {match ? (
                      <>
                        <CircleCheck size={17} aria-hidden="true" />
                        <div>
                          <strong>{match.title}</strong>
                          <small>
                            {[match.disc, match.track]
                              .filter(Boolean)
                              .join(".")}{" "}
                            · {match.artist}
                          </small>
                        </div>
                        <span>{match.seconds ? time(match.seconds) : "—"}</span>
                      </>
                    ) : (
                      <>
                        <CircleMinus size={17} aria-hidden="true" />
                        <strong>Пропустить</strong>
                        <span />
                      </>
                    )}
                    <ChevronDown size={16} aria-hidden="true" />
                    <select
                      aria-label={`Сопоставить трек ${i + 1} · ${f.title}`}
                      disabled={busy}
                      value={choices[i]}
                      onChange={(e) => {
                        const next = [...choices];
                        next[i] = Number(e.target.value);
                        setChoices(next);
                      }}
                    >
                      <option value={-1}>Пропустить</option>
                      {selected.tracks.map((t, j) => (
                        <option
                          key={j}
                          value={j}
                          disabled={
                            !t.recording ||
                            !t.title ||
                            (used.has(j) && choices[i] !== j)
                          }
                        >
                          {t.disc}.{t.track} · {t.title} — {t.artist} ·{" "}
                          {time(t.seconds)}
                        </option>
                      ))}
                    </select>
                  </div>
                </div>
              );
            })}
          </div>
          {error && <p role="alert">{error}</p>}
          <div className="match-actions">
            <div aria-live="polite">
              <strong>
                Сопоставлено {count} из {files.length}
              </strong>
              {!!skipped && (
                <small>Пропущенные файлы останутся без изменений</small>
              )}
            </div>
            <Button
              loading={busy}
              disabled={!count}
              onClick={() =>
                perform(async () => {
                  const { tracks, ...album } = selected;
                  await api(
                    "metadata",
                    files.flatMap((f, i) =>
                      choices[i] < 0
                        ? []
                        : [
                            {
                              id: f.id,
                              revision: f.revision,
                              ...album,
                              genre: album.genre || undefined,
                              date: album.date || undefined,
                              ...tracks[choices[i]],
                            },
                          ],
                    ),
                  );
                  await refresh();
                  close();
                })
              }
            >
              Применить · {count}
            </Button>
          </div>
        </div>
      )}
    </>
  );
}
