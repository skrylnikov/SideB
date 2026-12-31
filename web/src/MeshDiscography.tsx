import { virtual } from "./Virtual";
import { useMemo, useState } from "react";
import { Button, Checkbox, Loader } from "@mantine/core";
import { ArrowRight, Check, Globe, RefreshCw } from "lucide-react";
import { albumKey, type Track } from "./player";
import {
  compareMesh,
  queryText,
  searchable,
  type Lookup,
  type ResponseSet,
} from "./discoverReleases";

export type Discovery = { query: Lookup; result?: ResponseSet };
const labels = {
  local: "В коллекции",
  missing: "Нет в коллекции",
  uncertain: "Сверить издание",
};

export function MeshDiscography({
  page,
  all,
  search,
  openAlbum,
}: {
  page: Discovery;
  all: Track[];
  search: (query: Lookup, retry?: boolean) => void;
  openAlbum: (key: string) => void;
}) {
  const { query: q, result } = page;
  const [onlyMissing, filter] = useState(false);
  const model = useMemo(
    () => result && compareMesh(q, result, all),
    [q, result, all],
  );
  const count =
    model?.releases.filter((r) => r.status === "missing").length ?? 0;
  return (
    <article className="artist-profile discovery">
      <div className="discovery-head">
        <div>
          <small>
            <Globe size={15} />{" "}
            {q.album ? "Поиск треков" : "Дискография в SiftMesh"}
          </small>
          <h2>{q.album || q.artist}</h2>
          {q.album && <p>{[q.artist, q.year].filter(Boolean).join(" · ")}</p>}
        </div>
        {result && (
          <Button
            variant="light"
            leftSection={<RefreshCw size={14} />}
            onClick={() => {
              filter(false);
              search(q, true);
            }}
          >
            Обновить
          </Button>
        )}
      </div>
      {!result && (
        <p role="status">
          <Loader size="xs" /> Ищем в SiftMesh…
        </p>
      )}
      {result?.warnings.map((text) => (
        <p className="discovery-warning" key={text} role="alert">
          {text}
        </p>
      ))}
      {result?.entries.some((e) => e.stale) && (
        <p className="discovery-warning" role="alert">
          Есть резервные данные давностью до 24 часов. Некоторые публикации
          могли отозвать.
        </p>
      )}
      {result && result.received > 0 && model && (
        <>
          <p className="discovery-note">
            Состав релизов и дискография могут быть неполными.
          </p>
          {model.homonyms && (
            <p className="discovery-warning">
              В коллекции есть тёзки. У сетевых карточек нет идентификатора
              исполнителя.
            </p>
          )}
          {!model.releases.length ? (
            <p role="status">
              В полученных карточках совпадений по исполнителю
              {q.album ? " и изданию" : ""} нет.
            </p>
          ) : (
            <>
              {model.discoveries.length > 0 && (
                <section>
                  <h3>Новые исполнители в совместных треках</h3>
                  <div className="artist-links">
                    {model.discoveries.map((name) =>
                      searchable(name) ? (
                        <button
                          key={name}
                          onClick={() => search({ artist: name })}
                          title={"Искать в SiftMesh · " + name}
                        >
                          {name} <ArrowRight size={14} />
                        </button>
                      ) : (
                        <span key={name}>{name}</span>
                      ),
                    )}
                  </div>
                </section>
              )}
              <div className="discovery-filter">
                <h3>
                  {q.album ? "Результаты" : "Релизы и отдельные треки"} ·{" "}
                  {model.releases.length}
                </h3>
                {!q.album && count > 0 && (
                  <Checkbox
                    label={"Нет в коллекции · " + count}
                    checked={onlyMissing}
                    onChange={(e) => filter(e.currentTarget.checked)}
                  />
                )}
              </div>
              {virtual(
                model.releases.filter(
                  (r) => !onlyMissing || r.status === "missing",
                ),
                (r) => {
                  const query = {
                    artist: q.artist,
                    album: r.album,
                    year: r.year,
                  };
                  return (
                    <details
                      className="discovery-item"
                      key={r.id}
                      open={!!q.album || model.releases.length === 1}
                    >
                      <summary>
                        <span>
                          <b>{r.album || r.rows[0].card.title}</b>
                          <small>
                            {[
                              r.year,
                              r.album
                                ? r.rows.length + " тр. в выдаче"
                                : "Без альбома",
                              r.rows.some((row) => row.stale) &&
                                "Есть устаревшие данные",
                            ]
                              .filter(Boolean)
                              .join(" · ")}
                          </small>
                        </span>
                        <span className={"discovery-state " + r.status}>
                          {labels[r.status]}
                        </span>
                      </summary>
                      {virtual(r.rows, ({ card, stale, matched }, i) => (
                        <div className="discovery-song" key={i}>
                          <div>
                            <b>{card.title}</b>
                            <small>{card.artist}</small>
                          </div>
                          <div>
                            {matched && (
                              <small>
                                <Check size={13} /> Совпали теги
                              </small>
                            )}
                            <small>Участники{stale ? " · устарело" : ""}</small>
                          </div>
                        </div>
                      ))}
                      <div className="discovery-actions">
                        {!q.album &&
                          r.album &&
                          searchable(queryText(query)) && (
                            <button onClick={() => search(query)}>
                              Искать треки альбома <ArrowRight size={15} />
                            </button>
                          )}
                        {r.local && r.album && (
                          <button onClick={() => openAlbum(albumKey(r.local!))}>
                            Открыть в коллекции <ArrowRight size={15} />
                          </button>
                        )}
                      </div>
                    </details>
                  );
                },
              )}
              <p className="discovery-note">
                Сравнение по имени, альбому и году. Совпадение тегов не
                подтверждает идентичность записи. При переходе к артисту или
                поиске треков сеть получит текст нового запроса.
              </p>
            </>
          )}
        </>
      )}
    </article>
  );
}
