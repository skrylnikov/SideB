import type { MeshPreview } from "./discoverReleases";
import { Embeat } from "./Embeat";
import { virtual } from "./Virtual";
import { useEffect, useState } from "react";
import {
  Button,
  Checkbox,
  MultiSelect,
  Select,
  TextInput,
} from "@mantine/core";
import { playCommunity, type Track } from "./player";
import type { Comparison } from "./SiftMesh";

type Api = (
  path: string,
  body?: unknown,
  signal?: AbortSignal,
  preview?: (data: MeshPreview) => void,
) => Promise<any>;
export type Config = {
  revision: number;
  mode: string;
  receive: boolean;
  albums: [string, number, number][];
  policies: Record<string, string>;
  report: {
    author?: string;
    originals?: number;
    indexed?: number;
    replicated?: number;
    holders?: {
      peer: string;
      tier: string;
      verified_hours: number;
      confirmed: number;
      result?: string;
      checked?: number;
      oldest?: number;
      room?: number;
    }[];
    withdrawing?: number;
    failed?: number;
    skipped?: number;
    error?: string;
    bytes?: number;
  };
};
type Hit = {
  playable?: Track;
  card: { artist: string; album: string; title: string; year?: number };
  author: string;
  stale?: boolean;
  confirmed_at_ms?: number;
  authors: { id: string; trusted: boolean; stale: boolean }[];
};
type Result = {
  hits: Hit[];
  partial: boolean;
  direct?: boolean;
  stale?: boolean;
  index_pages?: number;
  holders?: number;
  routing?: { routed: number } | null;
  snapshot: Comparison["snapshot"];
  target?: Track;
};
const path = "siftmesh/community";
export const short = (s: string) => s.slice(0, 8) + "…" + s.slice(-8);
const labels: Record<string, string> = {
  off: "Выключено",
  selected: "Выбранные альбомы",
  all: "Вся библиотека",
};
export function Community({
  api,
  tracks,
  compare,
}: {
  api: Api;
  tracks: Track[];
  compare: (v: Comparison) => void;
}) {
  const [cfg, set] = useState<Config>(),
    [busy, wait] = useState(false),
    [error, fail] = useState(""),
    [mode, choose] = useState(""),
    [albums, pick] = useState<string[]>([]),
    [consent, agree] = useState(false),
    [query, type] = useState(""),
    [track, select] = useState<string | null>(null),
    [preview, showPreview] = useState<MeshPreview>(),
    [result, display] = useState<Result>();
  useEffect(() => {
    if (busy) return;
    const stop = new AbortController();
    let timer: number;
    async function poll() {
      try {
        const next: Config = await api(path, undefined, stop.signal);
        if (stop.signal.aborted) return;
        if (!cfg || cfg.revision !== next.revision) {
          choose(next.mode);
          pick(next.albums.filter((a) => a[2]).map((a) => a[0]));
          agree(false);
          display(undefined);
        }
        set(next);
      } catch (e) {
        if (!stop.signal.aborted) fail((e as Error).message);
      }
      if (!stop.signal.aborted) timer = window.setTimeout(poll, 7000);
    }
    void poll();
    return () => {
      stop.abort();
      clearTimeout(timer);
    };
  }, [api, busy, cfg?.revision]);
  async function perform(task: () => Promise<void>) {
    wait(true);
    fail("");
    try {
      await task();
    } catch (e) {
      fail((e as Error).message);
    } finally {
      wait(false);
    }
  }
  if (!cfg)
    return (
      <section className="mesh-box">
        <p role={error ? "alert" : "status"}>
          {error || "Проверяем настройки…"}
        </p>
      </section>
    );
  const c = cfg,
    r = c.report;
  const save = (change: object) =>
    perform(async () => {
      const fresh: Config = await api(path, {
        revision: c.revision,
        ...change,
      });
      set(fresh);
      agree(false);
      display(undefined);
    });
  const policy = (author: string, policy: string) =>
    perform(async () => {
      set({ ...c, policies: await api(path + "/trust", { author, policy }) });
      display(undefined);
    });
  const search = () =>
    perform(async () => {
      display(undefined);
      const target = tracks.find((t) => t.id === track);
      try {
        const data = await api(
          path + "/search",
          { text: query, track: target?.id },
          undefined,
          showPreview,
        );
        display({ ...data, target });
      } finally {
        showPreview(undefined);
      }
    });
  const options = c.albums.map(([value, n]) => ({
    value,
    label:
      JSON.parse(value).slice(0, 2).filter(Boolean).join(" · ") +
      " (" +
      n +
      ")",
  }));
  const count = c.albums.reduce(
    (n, [key, total]) =>
      n +
      (mode === "all" || (mode === "selected" && albums.includes(key))
        ? total
        : 0),
    0,
  );
  return (
    <>
      {error && <p role="alert">{error}</p>}
      <div className="mesh-grid">
        <section className="mesh-box">
          <div className="mesh-head">
            <h3>Мои публикации</h3>
            <span>{labels[c.mode]}</span>
          </div>
          <p>
            Публичны исполнитель, название, альбом, год, идентификатор автора и
            подпись. Любой участник сможет сохранить копию. Аудио и пути к
            файлам остаются на сервере.
          </p>
          <Select
            label="Что публиковать"
            allowDeselect={false}
            value={mode}
            disabled={busy}
            onChange={(v) => {
              choose(v || "off");
              agree(false);
            }}
            data={Object.entries(labels).map(([value, label]) => ({
              value,
              label,
            }))}
          />
          {mode === "selected" && (
            <MultiSelect
              searchable
              label="Альбомы"
              disabled={busy}
              value={albums}
              limit={40}
              data={options}
              onChange={(v) => {
                pick(v);
                agree(false);
              }}
            />
          )}
          <p>
            {mode === "off"
              ? "Отключение отправит отзыв ранее опубликованных карточек."
              : "Выбрано треков — " +
                count +
                ". " +
                (mode === "all"
                  ? "Новые треки попадут в сеть автоматически."
                  : "Сохраняется текущий состав альбомов.")}{" "}
            При недоступности узла резервная выдача возможна до 24 часов.
          </p>
          {mode !== "off" && (
            <Checkbox
              label="Разрешаю публичный доступ к выбранным метаданным"
              checked={consent}
              disabled={busy}
              onChange={(e) => agree(e.currentTarget.checked)}
            />
          )}
          <div className="mesh-actions">
            <Button
              disabled={
                busy ||
                (mode !== "off" && (!consent || !count)) ||
                (mode === "off" && c.mode === "off")
              }
              onClick={() =>
                save({
                  mode,
                  consent,
                  albums: mode === "selected" ? albums : [],
                })
              }
            >
              {mode === "off" ? "Отозвать публикации" : "Применить публикацию"}
            </Button>
          </div>
          {r.author && (
            <>
              <p role="status">
                Подтверждено {r.indexed} из {r.originals}
                {r.replicated != null &&
                  ` · Две копии у участников для ${r.replicated} треков`}{" "}
                · На отзыв {r.withdrawing} · Пропущено {r.skipped}
              </p>
              {r.holders && r.holders.length > 0 && (
                <details>
                  <summary>Проверки хранения · {r.holders.length}</summary>
                  {virtual(r.holders, (h) => (
                    <p key={h.peer} title={h.peer}>
                      <strong>{short(h.peer)}</strong> ·{" "}
                      {(
                        {
                          trial: "На проверке",
                          reserve: "Резерв",
                          preferred: "Надёжный",
                          suspended: "Приостановлен",
                        } as Record<string, string>
                      )[h.tier] || h.tier}
                      <br />
                      Подтверждено копий · {h.confirmed}
                      {h.oldest && (
                        <>
                          {" "}
                          · Старейшее подтверждение{" "}
                          {new Date(h.oldest).toLocaleString("ru")}
                        </>
                      )}
                      <br />
                      Успешные проверки за неделю · {h.verified_hours} ч
                      {h.checked && (
                        <>
                          {" "}
                          ·{" "}
                          {h.result === "valid"
                            ? "Прочитано"
                            : h.result === "miss"
                              ? "Нет ответа"
                              : "Расхождение"}{" "}
                          {new Date(h.checked).toLocaleString("ru")}
                        </>
                      )}
                      {h.room != null && (
                        <>
                          {" "}
                          · Доступно для записи {Math.floor(
                            h.room / 1048576,
                          )}{" "}
                          МиБ
                        </>
                      )}
                    </p>
                  ))}
                </details>
              )}
              <p title={r.author}>
                Мой ключ {short(r.author)} · Оригиналы{" "}
                {Math.ceil((r.bytes || 0) / 1024).toLocaleString("ru")} КиБ
              </p>
            </>
          )}
          {r.error && (
            <p role="alert">
              Сбой синхронизации ({r.error}). В очереди с ошибкой{" "}
              {r.failed || 0}. Повторим автоматически.
            </p>
          )}
        </section>
        <section className="mesh-box">
          <h3>Поиск по карточкам</h3>
          <Checkbox
            disabled={busy}
            label="Искать в сообществе SiftMesh"
            checked={c.receive}
            onChange={(e) => save({ receive: e.currentTarget.checked })}
          />
          <p>
            SideB отправляет запрос напрямую участникам, которые обслуживают
            индекс. Они видят текст запроса и IP сервера SideB. Точки входа
            помогают найти участников. Подпись подтверждает авторство, точность
            тегов проверяете вы.
          </p>
          {c.receive && (
            <form
              onSubmit={(e) => {
                e.preventDefault();
                void search();
              }}
            >
              <TextInput
                label="Публичный запрос"
                value={query}
                onChange={(e) => type(e.currentTarget.value)}
                placeholder="Исполнитель, трек или альбом"
                maxLength={192}
              />
              <Select
                mt="sm"
                label="Сравнить с треком SideB"
                placeholder="Без сравнения"
                searchable
                clearable
                limit={30}
                value={track}
                onChange={(v) => {
                  select(v);
                  display(undefined);
                }}
                data={tracks.map((t) => ({
                  value: t.id,
                  label: t.artist + " — " + t.title,
                }))}
              />
              <Button
                mt="md"
                type="submit"
                disabled={busy || query.trim().length < 2}
              >
                Найти в сообществе
              </Button>
            </form>
          )}
          <p>
            Доверенные авторы выше в выдаче. Скрытые исключаются до объединения
            дублей. Настройки действуют на этом сервере.
          </p>
          {virtual(Object.entries(c.policies), ([id, v]) => (
            <div className="mesh-actions" key={id}>
              <span title={id}>
                {short(id)} · {v === "trusted" ? "Доверенный" : "Скрытый"}
              </span>
              <Button
                disabled={busy}
                size="xs"
                variant="subtle"
                onClick={() => policy(id, "neutral")}
              >
                Сбросить
              </Button>
            </div>
          ))}
        </section>
      </div>
      {c.receive && <Embeat api={api} />}
      {c.receive && preview && (
        <section className="mesh-box">
          <h3 role="status">
            {preview.preview === "cache" ? "Из кеша · Обновляем…" : "Проверяем доступность…"}
          </h3>
          {preview.hits.slice(0, 6).map(({ card }, i) => (
            <p key={i}>{card.artist} — {card.title}</p>
          ))}
        </section>
      )}
      {c.receive && result && (
        <section className="mesh-box">
          <h3>Найдено {result.hits.length}</h3>
          {result.holders != null ? (
            <p>
              Ответили хранилища — {result.holders}
              {result.routing && result.routing.routed > 0 && (
                <> · Из них во втором раунде — {result.routing.routed}</>
              )}
            </p>
          ) : (
            result.direct && (
              <p>
                Прямой поиск · Проверено страниц индекса:{" "}
                {result.index_pages ?? 0}
              </p>
            )
          )}
          {result.stale ? (
            <p role="alert">
              Часть данных могла устареть. Показаны копии, подтверждённые за
              последние 24 часа. Результаты могут быть неполными.
            </p>
          ) : (
            result.partial && (
              <p>Результаты охватывают только доступные копии.</p>
            )
          )}
          {virtual(
            result.hits,
            ({ card, authors, author, stale, confirmed_at_ms, playable }, i) => (
              <article className="mesh-box" key={i}>
                <strong>
                  {card.artist} — {card.title}
                </strong>
                <p>
                  {card.album} {card.year}
                </p>
                {stale && (
                  <p role="alert">
                    Устаревшая копия ·{" "}
                    {confirmed_at_ms &&
                      new Date(confirmed_at_ms).toLocaleString("ru")}
                  </p>
                )}
                {playable && (
                  <div className="mesh-actions">
                    <Button onClick={() => playCommunity(playable)}>Слушать через P2P</Button>
                    <Button disabled={busy} onClick={() => perform(async () => {
                      await api("siftmesh/saved", {id: playable.id, version: playable.meshVersion,
                        target: 160, upgrade: false, original: false, economy: false});
                    })}>Сохранить в библиотеку</Button>
                  </div>
                )}
                {authors.map((a) => (
                  <div className="mesh-actions" key={a.id}>
                    <span title={a.id}>
                      {short(a.id)} {a.trusted ? "· Доверенный" : ""}{" "}
                      {a.stale ? "· Резервная копия" : ""}
                    </span>
                    {!a.trusted && (
                      <Button
                        disabled={busy}
                        variant="light"
                        size="xs"
                        onClick={() => policy(a.id, "trusted")}
                      >
                        Доверять
                      </Button>
                    )}
                    <Button
                      disabled={busy}
                      variant="subtle"
                      size="xs"
                      onClick={() => policy(a.id, "blocked")}
                    >
                      Скрыть автора
                    </Button>
                  </div>
                ))}
                {result.target && (
                  <Button
                    mt="md"
                    variant="light"
                    disabled={
                      result.target.artist === card.artist &&
                      result.target.title === card.title
                    }
                    onClick={() =>
                      compare({
                        target: result.target!,
                        snapshot: result.snapshot,
                        fields: { title: card.title, artist: card.artist },
                        source: "SiftMesh · " + short(author),
                      })
                    }
                  >
                    Сравнить
                  </Button>
                )}
              </article>
            ),
          )}
        </section>
      )}
    </>
  );
}
