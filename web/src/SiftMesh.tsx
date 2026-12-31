import { Cover } from "./Cover";
import { virtual } from "./Virtual";
import {
  CreditFilters,
  CreditLabels,
  EditParticipants,
  initialCredits,
  type CreditFilter,
} from "./Participants";
import { useEffect, useState } from "react";
import { useStore } from "@nanostores/react";
import {
  Button,
  Checkbox,
  Modal,
  Progress,
  Select,
  TextInput,
} from "@mantine/core";
import {
  AudioLines,
  Disc3,
  Globe,
  Network as Nodes,
  HardDrive,
  ArrowRight,
  Pause,
  Play,
} from "lucide-react";
import {
  type Track,
  library,
  queue,
  index,
  playing,
  start,
  toggle,
  soundIndex,
} from "./player";
import { Community } from "./Community";
import { Volunteer } from "./Volunteer";
import { MeshMap } from "./MeshMap";

type Api = (path: string, body?: unknown, signal?: AbortSignal) => Promise<any>;
type Snapshot = { revision: number; stamp: string };
type Fields = Partial<Pick<Track, "artist" | "title">>;
export type Comparison = {
  target: Track;
  snapshot: Snapshot;
  fields: Fields;
  source: string;
};
type Evidence = {
  distance: number | null;
  common: string[];
  warnings: string[];
};
type Report = {
  engine: boolean;
  recordings?: boolean;
  audio: boolean;
  network: boolean;
  running: boolean;
  done: number;
  total: number;
  fingerprints: number;
  indexed: number;
  error: string | null;
  snapshots: Record<string, Snapshot>;
  pairs: (Evidence & { left: string; right: string; status: string })[] | null;
};
type Response = {
  snapshot: Snapshot;
  partial?: boolean;
  status?: string;
  candidates?: (Evidence & { id: string; fields?: Fields; source: string })[];
  names?: Record<string, string>;
  grouped?: boolean;
  hits?: {
    sources?: string[];
    id: string;
    fields: Fields & { album?: string };
    cosine?: number;
  }[];
};
const labels = { artist: "Исполнитель", title: "Название" };
const changes = (t: Track, fields: Fields) =>
  (["title", "artist"] as const).filter(
    (k) => fields[k]?.trim() && fields[k]?.trim() !== t[k]?.trim(),
  );
const title = (t: Fields) =>
  [t.artist, t.title].filter(Boolean).join(" — ") || "Без названия";
const warnings: Record<string, string> = {
  external_id_conflict: "разные ID",
  version: "другая версия",
  duration: "разная длина",
  edition: "другое издание",
  version_unverified: "уточните версию",
  edition_unverified: "уточните издание",
  ambiguous: "несколько кандидатов",
  inconsistent_sources: "источники расходятся",
  indirect: "косвенная связь",
  fingerprint_distance: "отпечатки отличаются",
};
function reason(e: Evidence) {
  return [
    ...e.common,
    e.distance != null
      ? "Отличие отпечатков " +
        (e.distance * 100).toLocaleString("ru", { maximumFractionDigits: 2 }) +
        "%"
      : null,
    ...e.warnings.map((x) => warnings[x] || x),
  ]
    .filter(Boolean)
    .join(" · ");
}

function Song({ t }: { t: Track }) {
  const active = useStore(queue)[useStore(index)] === t.id;
  const on = useStore(playing) && active;
  return (
    <button
      className="mesh-song"
      onClick={() => (active ? toggle() : start([t]))}
      title={title(t)}
    >
      <span className="cover">
        {t.cover ? <Cover t={t} /> : <Disc3 />}
        <span>{on ? <Pause size={17} /> : <Play size={17} />}</span>
      </span>
      <div>
        <b>{title(t)}</b>
        <small>
          {[
            t.album,
            t.format.toUpperCase(),
            Math.floor(t.duration / 60) +
              ":" +
              String(Math.floor(t.duration % 60)).padStart(2, "0"),
          ]
            .filter(Boolean)
            .join(" · ")}
        </small>
      </div>
    </button>
  );
}

function Preview({
  selection,
  save,
  close,
}: {
  selection: Comparison;
  save: (fields: Fields) => Promise<void>;
  close: () => void;
}) {
  const { target, fields, source } = selection;
  const [chosen, set] = useState<Fields>({});
  const [error, fail] = useState(""),
    [busy, wait] = useState(false);
  return (
    <Modal
      opened
      title="Сравнить метаданные"
      onClose={() => {
        if (!busy) close();
      }}
      centered
    >
      <div className="mesh">
        <Song t={target} />
        <p>Предложение от {source}. Отметьте поля для замены.</p>
        {changes(target, fields).map((k) => (
          <div className="mesh-diff" key={k}>
            <Checkbox
              label={labels[k]}
              checked={!!chosen[k]}
              onChange={(e) =>
                set({
                  ...chosen,
                  [k]: e.target.checked ? fields[k] : undefined,
                })
              }
            />
            <div>
              {target[k] || "Не указано"} <ArrowRight size={14} />{" "}
              <strong>{fields[k]}</strong>
            </div>
          </div>
        ))}
        <p>Изменения попадут в историю SideB. Теги файла останутся прежними.</p>
        {error && <p role="alert">{error}</p>}
        <Button
          fullWidth
          loading={busy}
          disabled={!Object.values(chosen).some(Boolean)}
          onClick={async () => {
            wait(true);
            try {
              await save(chosen);
            } catch (e) {
              fail((e as Error).message);
            } finally {
              wait(false);
            }
          }}
        >
          Применить выбранное
        </Button>
      </div>
    </Modal>
  );
}

function Network({
  tracks,
  api,
  compare,
  enabled,
}: {
  tracks: Track[];
  api: Api;
  compare: (s: Comparison) => void;
  enabled?: boolean;
}) {
  const [trackId, pick] = useState<string | null>(null),
    [text, setText] = useState("");
  const [busy, wait] = useState(""),
    [problem, fail] = useState(""),
    [result, show] = useState<Response>();
  const t = tracks.find((t) => t.id === trackId);
  const sounds = useStore(soundIndex);
  const near =
    sounds?.rankings["CLAP Music"]?.[sounds.ids.indexOf(trackId ?? "")]
      ?.slice(0, 6)
      .map((i) => tracks.find((t) => t.id === sounds.ids[i]))
      .filter((t): t is Track => !!t) ?? [];
  async function search(mode: "text" | "identify" | "similar") {
    wait(mode);
    show(undefined);
    fail("");
    try {
      show(
        await api(
          "siftmesh/query",
          mode === "text" ? { mode, text } : { mode, id: trackId },
        ),
      );
    } catch (e) {
      fail((e as Error).message);
    } finally {
      wait("");
    }
  }
  const partial = result?.partial || result?.status === "partial";
  return (
    <>
      <div className="mesh-box">
        <h3>По треку из библиотеки</h3>
        <Select
          placeholder="Введите название или исполнителя"
          aria-label="Трек для поиска"
          searchable
          clearable
          disabled={!!busy}
          limit={40}
          nothingFoundMessage="Нет такого трека"
          value={trackId}
          data={tracks.map((t) => ({
            value: t.id,
            label: title(t) + (t.album ? " · " + t.album : ""),
          }))}
          onChange={(v) => {
            pick(v);
            show(undefined);
            fail("");
          }}
        />
        {enabled ? (
          <>
            <div className="mesh-actions">
              <Button
                disabled={!t || !!busy}
                loading={busy === "identify"}
                onClick={() => search("identify")}
              >
                Найти запись
              </Button>
              <Button
                variant="light"
                disabled={!t || !!busy}
                loading={busy === "similar"}
                onClick={() => search("similar")}
              >
                Похожие по звучанию
              </Button>
            </div>
            <p>
              В Core v2 хранители получат отпечаток Chromaprint для
              распознавания или вектор CLAP для поиска похожих треков. Аудиофайл
              остаётся здесь.
            </p>
            <form
              onSubmit={(e) => {
                e.preventDefault();
                search("text");
              }}
              className="mesh-actions"
            >
              <TextInput
                value={text}
                placeholder="Исполнитель, альбом или трек в сети"
                aria-label="Поиск по сети"
                disabled={!!busy}
                onChange={(e) => setText(e.target.value)}
              />
              <Button
                type="submit"
                disabled={!text.trim() || !!busy}
                loading={busy === "text"}
              >
                Найти
              </Button>
            </form>
          </>
        ) : enabled === false ? (
          <p>Для поиска по отпечатку и звучанию подключите SiftMesh.</p>
        ) : null}
        {problem && <p role="alert">{problem}</p>}
      </div>
      {result && (
        <div className="mesh-box">
          <h3>
            {result.status === "match"
              ? "Запись найдена"
              : result.status === "review"
                ? "Нужна проверка"
                : "Результаты из сети"}
          </h3>
          {partial && (
            <p role="alert">
              Часть каталога недоступна. Выдача может быть неполной.
            </p>
          )}
          {!partial && !result.hits?.length && !result.candidates?.length && (
            <p>Совпадений нет.</p>
          )}
          {virtual(result.candidates ?? [], (c, i) => (
            <div className="mesh-hit" key={c.id}>
              <b>{c.fields ? title(c.fields) : c.id}</b>
              <small>
                {reason(c)} · {c.id} ·{" "}
                {result.names?.[c.source] ?? c.source.slice(-9)}
              </small>
              {i === 0 &&
                t &&
                c.fields &&
                result.status === "match" &&
                result.snapshot.revision === t.revision &&
                changes(t, c.fields).length > 0 && (
                  <Button
                    variant="light"
                    size="xs"
                    onClick={() =>
                      compare({
                        target: t,
                        source: "SiftMesh · " + c.source.slice(-9),
                        snapshot: result.snapshot,
                        fields: c.fields!,
                      })
                    }
                  >
                    Сравнить поля
                  </Button>
                )}
            </div>
          ))}
          {result.grouped === false && (
            <p>Идёт сверка записей. Пока возможны повторы.</p>
          )}
          {virtual(result.hits ?? [], (h) => (
            <div key={h.id} className="mesh-hit">
              <b>{title(h.fields)}</b>
              {!!h.sources?.length && (
                <div className="mesh-origins">
                  {h.sources.map((id) => (
                    <span key={id}>{result.names?.[id] ?? id.slice(-9)}</span>
                  ))}
                </div>
              )}
              <small>
                {[
                  h.fields.album,
                  h.sources?.length ? null : h.id,
                  h.cosine != null ? "Косинус " + h.cosine.toFixed(3) : null,
                ]
                  .filter(Boolean)
                  .join(" · ")}
              </small>
            </div>
          ))}
        </div>
      )}
      {t && !near.length && (
        <p>
          Нет локальных рекомендаций для этого трека. Проверьте индекс CLAP
          Music.
        </p>
      )}
      {t && near.length > 0 && (
        <div className="mesh-box">
          <h3>Похожие в вашей библиотеке</h3>
          <div className="mesh-grid">
            {near.map((other) => (
              <Song key={other.id} t={other} />
            ))}
          </div>
        </div>
      )}
    </>
  );
}

type RecordingActions = { add: (t: Track) => void; edit: (t: Track) => void };
type Results = {
  files: number;
  recordings: number;
  grouped: number;
  editions: number;
  outside: number;
  total: number;
  groups: string[][];
  version: number;
  matches: [string, string, boolean][];
};

function MatchRecordings({
  api,
  track,
  tracks,
  page,
  close,
}: {
  api: Api;
  track: Track;
  tracks: Track[];
  page: Results;
  close: () => void;
}) {
  const saved = page.matches.flatMap(([a, b, same]) =>
    a === track.id || b === track.id
      ? [{ id: a === track.id ? b : a, same }]
      : [],
  );
  const siblings =
    page.groups
      .find((ids) => ids.includes(track.id))
      ?.filter((id) => id !== track.id) ?? [];
  const [right, select] = useState<string | null>(
    siblings[0] ?? saved[0]?.id ?? null,
  );
  const [error, fail] = useState("");
  const [busy, working] = useState(false);
  const selected = saved.find((m) => m.id === right);
  const label = (t: Track) =>
    [
      t.artist + " — " + t.title,
      t.album || "Вне издания",
      t.date,
      [t.disc, t.track].filter(Boolean).join("."),
      t.format,
      t.id.slice(0, 8),
    ]
      .filter(Boolean)
      .join(" · ");
  async function save(choice: "same" | "different" | "auto") {
    working(true);
    try {
      await api("siftmesh/recordings/match", {
        left: track.id,
        right,
        choice,
        version: page.version,
      });
      close();
    } catch (e) {
      fail((e as Error).message);
      working(false);
    }
  }
  return (
    <Modal opened onClose={close} title="Сопоставить записи" size="lg">
      <strong>{label(track)}</strong>
      <Select
        mt="md"
        label="Второй файл"
        comboboxProps={{ withinPortal: false }}
        placeholder="Найти по названию, исполнителю или изданию"
        searchable
        limit={40}
        data={tracks
          .filter((t) => t.id !== track.id)
          .map((t) => ({ value: t.id, label: label(t) }))}
        value={right}
        onChange={(v) => {
          select(v);
          fail("");
        }}
        nothingFoundMessage="Нет совпадений"
      />
      {right && (
        <p>
          {selected
            ? selected.same
              ? "Вручную объединены"
              : "Вручную разделены"
            : siblings.includes(right)
              ? "Объединены автоматически"
              : "Автоматический режим"}
        </p>
      )}
      <div className="mesh-actions">
        <Button
          disabled={busy || !right || selected?.same === true}
          onClick={() => save("same")}
        >
          Одна запись
        </Button>
        <Button
          variant="light"
          disabled={busy || !right || selected?.same === false}
          onClick={() => save("different")}
        >
          Разные записи
        </Button>
        {selected && (
          <Button variant="subtle" disabled={busy} onClick={() => save("auto")}>
            Вернуть авто
          </Button>
        )}
      </div>
      {error && <p role="alert">{error}</p>}
      <p>
        Решение действует для этой пары в вашей библиотеке. Файлы и выбранные
        версии в плейлистах сохранятся.
      </p>
      {!!saved.length && (
        <>
          <strong>Ваши решения</strong>
          {virtual(saved, (m) => {
            const other = tracks.find((t) => t.id === m.id);
            return (
              other && (
                <button
                  className="result"
                  key={m.id}
                  onClick={() => {
                    select(m.id);
                    fail("");
                  }}
                >
                  {label(other)}
                  <small>{m.same ? "Одна запись" : "Разные записи"}</small>
                </button>
              )
            );
          })}
        </>
      )}
    </Modal>
  );
}

function Recordings({
  api,
  refresh,
  text,
  tracks,
  add,
  edit,
}: RecordingActions & {
  api: Api;
  refresh: () => Promise<void>;
  text: string;
  tracks: Track[];
}) {
  const [multiple, onlyMultiple] = useState(false);
  const [credits, setCredits] = useState(initialCredits);
  const [editing, openCredits] = useState<{ track: Track; version: number }>();
  function changeCredits(f: CreditFilter) {
    move(0);
    setCredits(f);
  }
  const [offset, move] = useState(0);
  useEffect(() => move(0), [text]);
  const [retry, again] = useState(0);
  const [error, fail] = useState("");
  const [data, show] = useState<Results>();
  const [pair, compare] = useState<{ track: Track; page: Results }>();
  const byId = new Map(tracks.map((t) => [t.id, t]));

  useEffect(() => {
    let current = true;
    show(undefined);
    fail("");
    const timer = window.setTimeout(async () => {
      try {
        const page: Results = await api("siftmesh/recordings", {
          q: text,
          ...credits,
          multiple,
          offset,
        });
        if (!current) return;
        if (offset > 0 && offset >= page.total) move(0);
        else show(page);
      } catch (e) {
        if (current) fail((e as Error).message);
      }
    }, 250);
    return () => {
      current = false;
      clearTimeout(timer);
    };
  }, [text, multiple, credits, offset, api, tracks, retry]);

  function variant(t: Track) {
    return (
      <div className="recording-file" key={t.id}>
        <Song t={t} />
        <div>
          <Button size="xs" variant="light" onClick={() => add(t)}>
            В плейлист
          </Button>
          {data && (
            <Button
              size="xs"
              variant="subtle"
              onClick={() => openCredits({ track: t, version: data.version })}
            >
              Участники
            </Button>
          )}
          {data && tracks.length > 1 && (
            <Button
              size="xs"
              variant="subtle"
              onClick={() => compare({ track: t, page: data })}
            >
              Сопоставить
            </Button>
          )}
          <Button size="xs" variant="subtle" onClick={() => edit(t)}>
            Изменить
          </Button>
        </div>
        <CreditLabels track={t} change={changeCredits} />
      </div>
    );
  }
  return (
    <div className="mesh-box recordings">
      {editing && (
        <EditParticipants
          {...editing}
          api={api}
          refresh={refresh}
          close={() => {
            openCredits(undefined);
            again((x) => x + 1);
          }}
        />
      )}
      {pair && (
        <MatchRecordings
          {...pair}
          api={api}
          tracks={tracks}
          close={() => {
            compare(undefined);
            again((x) => x + 1);
          }}
        />
      )}
      <div className="mesh-head">
        <div>
          <h3>Записи библиотеки</h3>
          <p>
            Одна запись может встречаться в нескольких изданиях. Поиск работает
            локально.
          </p>
        </div>
        <Checkbox
          label="Только с вариантами"
          checked={multiple}
          onChange={(e) => {
            move(0);
            onlyMultiple(e.currentTarget.checked);
          }}
        />
      </div>
      <CreditFilters value={credits} change={changeCredits} tracks={tracks} />
      {error ? (
        <div className="mesh-actions">
          <p role="alert">{error}</p>
          <Button variant="light" onClick={() => again((x) => x + 1)}>
            Повторить
          </Button>
        </div>
      ) : !data ? (
        <p role="status">Ищем в локальном каталоге…</p>
      ) : (
        <>
          <div className="mesh-badge" aria-live="polite">
            Записей {data.recordings} · файлов {data.files} · с вариантами{" "}
            {data.grouped} · изданий {data.editions} · вне изданий{" "}
            {data.outside}
          </div>
          {!data.files ? (
            <p>Библиотека пуста. Добавьте музыку и запустите сканирование.</p>
          ) : !data.total ? (
            <p>Записей не найдено. Измените запрос или снимите фильтр.</p>
          ) : data.total === data.groups.length ? (
            <p>Найдено записей · {data.total}</p>
          ) : (
            <p>
              Показаны {offset + 1}–{offset + data.groups.length} из{" "}
              {data.total}
            </p>
          )}
          {data.groups.map((ids) => {
            const files = ids.map((id) => byId.get(id));
            if (!files.every((t): t is Track => !!t))
              return (
                <p key={ids[0]} role="status">
                  Состав библиотеки изменился. Обновите список.
                </p>
              );
            const [first, ...others] = files;
            return (
              <article key={ids[0]} className="recording-group">
                {variant(first)}
                {!!others.length && (
                  <details>
                    <summary>Другие варианты · {others.length}</summary>
                    {virtual(others, variant)}
                  </details>
                )}
              </article>
            );
          })}
          {(offset > 0 || data.total > data.groups.length) && (
            <div className="mesh-actions">
              <Button
                variant="light"
                size="xs"
                disabled={!offset}
                onClick={() => move(Math.max(0, offset - 30))}
              >
                Назад
              </Button>
              <Button
                variant="light"
                size="xs"
                disabled={offset + data.groups.length >= data.total}
                onClick={() => move(offset + data.groups.length)}
              >
                Дальше
              </Button>
            </div>
          )}
        </>
      )}
    </div>
  );
}

export default function SiftMesh({
  api,
  refresh,
  filter,
  add,
  edit,
  duplicates,
}: (
  | (RecordingActions & { duplicates?: false })
  | { duplicates: true; add?: never; edit?: never }
) & {
  api: Api;
  refresh: () => Promise<void>;
  filter: string;
}) {
  const tracks = useStore(library);
  const [report, set] = useState<Report>(),
    [page, setPage] = useState(
      duplicates
        ? "duplicates"
        : location.hash === "#siftmesh-recordings"
          ? "recordings"
          : location.hash === "#siftmesh-community"
            ? "community"
            : location.hash === "#siftmesh-volunteer"
              ? "volunteer"
              : location.hash === "#siftmesh-network"
                ? "map"
                : "search",
    ),
    [selection, select] = useState<Comparison>();
  const network = page === "search";
  const standalone =
    page === "map" || page === "volunteer" || page === "community";
  function mode(name: string) {
    setPage(name);
    history.replaceState(
      null,
      "",
      name === "recordings"
        ? "#siftmesh-recordings"
        : name === "community"
          ? "#siftmesh-community"
          : name === "volunteer"
            ? "#siftmesh-volunteer"
            : name === "map"
              ? "#siftmesh-network"
              : "#siftmesh",
    );
  }
  const [problem, fail] = useState(""),
    [notice, notify] = useState(""),
    [tick, reload] = useState(0),
    [starting, wait] = useState(false);
  useEffect(() => {
    if (standalone && report) return;
    let active = true,
      timer: number,
      pending: AbortController | undefined;
    const load = async () => {
      const request = new AbortController();
      pending = request;
      const deadline = window.setTimeout(() => request.abort(), 8000);
      try {
        const data: Report = await api("siftmesh", undefined, request.signal);
        if (!data || typeof data.running !== "boolean")
          throw Error("Сервер не вернул статус проверки.");
        if (active) {
          set(data);
          fail("");
          if (!standalone && data.running)
            timer = window.setTimeout(load, 1100);
        }
      } catch (e) {
        if (active)
          fail(
            request.signal.aborted
              ? "SideB не ответил за 8 секунд. Запрос статуса можно повторить."
              : (e as Error).message || "Не удалось получить статус проверки.",
          );
      } finally {
        clearTimeout(deadline);
      }
    };
    void load();
    return () => {
      active = false;
      pending?.abort();
      clearTimeout(timer);
    };
  }, [tick, api, standalone]);
  const byId = new Map(tracks.map((t) => [t.id, t]));
  const pairs =
    duplicates && report?.pairs
      ? report.pairs.filter(
          (p) =>
            byId.has(p.left) &&
            byId.has(p.right) &&
            [p.left, p.right].some((id) => {
              const t = byId.get(id);
              return (
                t &&
                [t.album, title(t)]
                  .join(" ")
                  .toLowerCase()
                  .includes(filter.toLowerCase().trim())
              );
            }),
        )
      : undefined;
  async function check() {
    wait(true);
    notify("");
    try {
      await api("siftmesh", {});
      reload((n) => n + 1);
    } catch (e) {
      fail((e as Error).message);
    } finally {
      wait(false);
    }
  }
  return (
    <section className="mesh">
      {!duplicates && <h1 className="page-title">SiftMesh</h1>}
      {!duplicates && (
        <div className="mesh-modes">
          {(report?.recordings || page === "recordings") && (
            <button
              className={page === "recordings" ? "selected" : ""}
              onClick={() => mode("recordings")}
            >
              <Disc3 size={16} /> Записи
            </button>
          )}
          <button
            className={network ? "selected" : ""}
            onClick={() => mode("search")}
          >
            <Globe size={16} /> Поиск по треку и в сети
          </button>
          <button
            className={page === "community" ? "selected" : ""}
            onClick={() => mode("community")}
          >
            <Globe size={16} /> Сообщество
          </button>
          <span className="mesh-spacer" />
          <button
            className={page === "map" ? "selected" : ""}
            onClick={() => mode("map")}
          >
            <Nodes size={16} />
            Карта сети
          </button>
          <button
            className={page === "volunteer" ? "selected" : ""}
            onClick={() => mode("volunteer")}
          >
            <HardDrive size={16} /> Мой узел
          </button>
        </div>
      )}
      {!duplicates && page === "recordings" ? (
        <Recordings
          refresh={refresh}
          api={api}
          text={filter.trim()}
          tracks={tracks}
          add={add}
          edit={edit}
        />
      ) : page === "community" ? (
        <Community api={api} tracks={tracks} compare={select} />
      ) : page === "volunteer" ? (
        <Volunteer api={api} publications={() => mode("community")} />
      ) : page === "map" ? (
        <MeshMap
          api={api}
          search={() => mode("search")}
          storage={() => mode("volunteer")}
        />
      ) : (
        <>
          {problem && (
            <div className="mesh-actions">
              <p role="alert">{problem}</p>
              <Button
                size="xs"
                variant="light"
                onClick={() => {
                  fail("");
                  reload((n) => n + 1);
                }}
              >
                Обновить статус
              </Button>
            </div>
          )}
          {!network && report?.error && <p role="alert">{report.error}</p>}
          {notice && <p role="status">{notice}</p>}
          {!report && !problem && (
            <p role="status">
              {network
                ? "Проверяем настройки сетевого поиска…"
                : "Загружаем отчёт о дублях в этой библиотеке…"}
            </p>
          )}
          {network ? (
            <>
              <Button variant="light" onClick={() => mode("community")}>
                Искать по карточкам сообщества SiftMesh
              </Button>
              {(report?.network || tracks.length > 0) && (
                <Network
                  tracks={tracks}
                  api={api}
                  compare={select}
                  enabled={report && report.network && report.engine}
                />
              )}
            </>
          ) : (
            report && (
              <>
                <div className="mesh-box mesh-summary">
                  <div className="mesh-head">
                    <div>
                      <h3>
                        {report.running
                          ? report.total > 0 && report.done === report.total
                            ? "Сравниваем записи"
                            : "Проверяем файлы"
                          : report.pairs
                            ? "Дубли в этой библиотеке"
                            : "Найти повторные записи"}
                      </h3>
                      <p>
                        {report.running
                          ? report.done + " из " + report.total + " файлов"
                          : report.pairs
                            ? "Проверено " +
                              report.indexed +
                              " из " +
                              report.total +
                              " · По звуку " +
                              report.fingerprints +
                              " · Пар " +
                              (pairs?.length ?? 0)
                            : "Сравним отпечатки аудио и ID записей на этом устройстве. Файлы останутся на месте."}
                      </p>
                    </div>
                    <Button
                      leftSection={<AudioLines size={17} />}
                      disabled={!tracks.length || !report.engine}
                      loading={report.running || starting}
                      onClick={check}
                    >
                      {report.pairs
                        ? "Проверить ещё раз"
                        : "Проверить библиотеку"}
                    </Button>
                  </div>
                  {report.running && (
                    <Progress
                      color="dark"
                      value={(100 * report.done) / Math.max(1, report.total)}
                      animated
                    />
                  )}
                  {!report.engine ? (
                    <p role="alert">
                      Не найден siftmesh-node. Укажите SIDEB_SIFTMESH_BIN на
                      сервере.
                    </p>
                  ) : (
                    !report.audio && (
                      <p>Без fpcalc сравниваются только внешние ID.</p>
                    )
                  )}
                  {report.pairs && report.indexed < report.total && (
                    <p>
                      Пропущено {report.total - report.indexed} файлов без
                      пригодного отпечатка и ID.
                    </p>
                  )}
                </div>
                {pairs?.length === 0 && (
                  <p>
                    {report.pairs?.length
                      ? "По фильтру ничего не найдено."
                      : report.indexed > 1
                        ? "Среди проверенных записей дублей не найдено."
                        : "Недостаточно данных для сравнения."}
                  </p>
                )}
                {virtual(pairs ?? [], (pair) => {
                  const a = byId.get(pair.left),
                    b = byId.get(pair.right);
                  if (!a || !b) return null;
                  const stale = [a, b].some(
                    (t) => t.revision !== report.snapshots[t.id]?.revision,
                  );
                  return (
                    <div key={pair.left + pair.right} className="mesh-box">
                      <div className="mesh-badge">
                        <strong>
                          {pair.status === "match"
                            ? "Совпадение"
                            : "Нужна проверка"}
                        </strong>
                        <span>{reason(pair)}</span>
                      </div>
                      <div className="mesh-grid">
                        {[a, b].map((t) => {
                          const other = t === a ? b : a;
                          return (
                            <div key={t.id}>
                              <Song t={t} />
                              {!stale && changes(t, other).length > 0 && (
                                <button
                                  className="mesh-copy"
                                  onClick={() =>
                                    select({
                                      target: t,
                                      snapshot: report.snapshots[t.id],
                                      fields: other,
                                      source: "другой записи в библиотеке",
                                    })
                                  }
                                >
                                  Сравнить поля
                                </button>
                              )}
                            </div>
                          );
                        })}
                      </div>
                      {stale && (
                        <p>Метаданные изменились. Повторите проверку.</p>
                      )}
                    </div>
                  );
                })}
              </>
            )
          )}
        </>
      )}
      {selection && (
        <Preview
          selection={selection}
          close={() => select(undefined)}
          save={async (fields) => {
            await api("siftmesh/apply", {
              id: selection.target.id,
              snapshot: selection.snapshot,
              fields,
            });
            select(undefined);
            notify("Правка сохранена в истории трека.");
            await refresh();
          }}
        />
      )}
    </section>
  );
}
