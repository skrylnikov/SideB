import { Cover } from "./Cover";
import { virtual } from "./Virtual";
import { useEffect, useMemo, useState } from "react";
import { useStore } from "@nanostores/react";
import {
  clearDates,
  playable,
  rememberDates,
  toggleDates,
  start,
} from "./player";
import { syncListener, syncError } from "./listener";
import { day, lookup, summarize, type Api, type EventRow } from "./collection";
import { RefreshCw } from "lucide-react";
import { Report } from "./Report";

function cutoff(days: number) {
  if (!days) return 0;
  const date = new Date();
  date.setHours(0, 0, 0, 0);
  return date.setDate(date.getDate() - days + 1);
}
function YearReview({
  year,
  stats,
}: {
  year: number;
  stats: ReturnType<typeof summarize>;
}) {
  const top = [...stats.titles].sort((a, b) => b[1] - a[1])[0];
  const peak = Math.max(1, ...stats.months);
  return (
    <article className="year-review">
      <div className="year-record" aria-hidden="true">
        <b>{year}</b>
      </div>
      <div>
        <small>SIDEB · ИТОГИ {year}</small>
        <h2>{top?.[0] || "Ваш год в музыке"}</h2>
        {top && <div>Трек года · прослушиваний {top[1]}</div>}
        <div className="month-bars">
          {stats.months.map((n, i) => (
            <div key={i} title={n + " прослушиваний"}>
              <span
                style={{
                  height: Math.max(2, (56 * n) / peak),
                  opacity: n ? 1 : 0.3,
                }}
              />
              {"ЯФМАМИИАСОНД"[i]}
            </div>
          ))}
        </div>
        <small>
          Из SiftMesh · {stats.remote} из {stats.known} с известным источником.
          Длительность известна для {stats.timed} из {stats.count}.
        </small>
      </div>
    </article>
  );
}
export default function History({
  api,
  query,
  report,
}: {
  api: Api;
  query: string;
  report: boolean;
}) {
  const all = useStore(playable),
    dates = useStore(rememberDates);
  const [period, choose] = useState(30);
  const [events, set] = useState<EventRow[]>([]);
  const [revision, reload] = useState(0);
  const [error, fail] = useState("");
  const [loading, wait] = useState(true);
  const find = useMemo(() => lookup(all), [all]);
  useEffect(() => {
    const controller = new AbortController();
    const signal = controller.signal;
    async function load() {
      wait(true);
      fail("");
      await syncListener();
      if (syncError.get())
        throw Error("Профиль не синхронизирован. Повторите после подключения.");
      const result: EventRow[] = [];
      let cursor = "";
      for (;;) {
        const rows: EventRow[] = await api(
          "history?since=0" + cursor,
          undefined,
          signal,
        );
        result.push(...rows);
        if (rows.length < 1000) break;
        const last = rows[rows.length - 1];
        cursor = "&before=" + last.at + "&seq=" + last.seq;
      }
      if (!signal.aborted) set(result);
    }
    load()
      .catch((e) => {
        if (!signal.aborted) fail(e.message);
      })
      .finally(() => {
        if (!signal.aborted) wait(false);
      });
    return () => controller.abort();
  }, [api, revision]);
  const years = useMemo(
    () => [
      ...new Set(
        events
          .filter((e) => e.kind === "finish")
          .map((e) => new Date(e.at).getFullYear()),
      ),
    ],
    [events],
  );
  const year = period < 0 ? -period : 0;
  const since = year ? new Date(year, 0, 1).getTime() : cutoff(period);
  const until = year ? new Date(year + 1, 0, 1).getTime() : Infinity;
  const previous = year
    ? new Date(year - 1, 0, 1).getTime()
    : cutoff(period * 2);
  const stats = useMemo(
    () => summarize(events, since, find, until, previous),
    [events, since, find, until, previous],
  );
  const filter = query.trim().toLowerCase();
  const history = report
    ? []
    : events
        .filter((e) => e.kind === "heard" && e.at >= since && e.at < until)
        .filter((e) => {
          const t = e.item || find(null, e.track);
          return (
            !filter ||
            [t?.title, t?.artist, t?.album, e.mode]
              .join(" ")
              .toLowerCase()
              .includes(filter)
          );
        });
  return (
    <section className={report ? "personal report" : "personal"}>
      <h1 className="page-title">{report ? "Статистика" : "История"}</h1>
      <div className="personal-tools choices">
        {[
          [7, "Неделя"],
          [30, "30 дней"],
          [90, "90 дней"],
          [365, "365 дней"],
          [0, "Всё время"],
        ].map(([n, label]) => (
          <button
            key={n}
            aria-pressed={period === n}
            onClick={() => choose(Number(n))}
          >
            {label}
          </button>
        ))}
        {years.map((y) => (
          <button key={y} aria-pressed={year === y} onClick={() => choose(-y)}>
            Итоги {y}
          </button>
        ))}
        <button
          aria-label="Обновить историю"
          onClick={() => reload((v) => v + 1)}
          disabled={loading}
        >
          <RefreshCw size={17} />
        </button>
      </div>
      {error && <p role="alert">{error}</p>}
      {loading && <p>Загружаем историю…</p>}
      {report ? (
        stats.count ? (
          <Report stats={stats} period={period} since={since} />
        ) : (
          !loading &&
          !error && (
            <p>
              {dates
                ? "За этот период пока нет завершённых прослушиваний."
                : "Включите «Запоминать даты» в истории, чтобы собирать статистику."}
            </p>
          )
        )
      ) : (
        <>
          {!!year && stats.count > 0 && (
            <YearReview year={year} stats={stats} />
          )}
          <div className="personal-stats">
            <div>
              <b>{Math.round(stats.seconds / 60)}</b> минут
            </div>
            <div>
              <b>{stats.count}</b> прослушиваний
            </div>
            <div>
              <b>{stats.artists.size}</b> исполнителей
            </div>
            <div>
              <b>{stats.discoveries.length}</b> новых
            </div>
          </div>
          <p>
            За период учитываем завершённые треки, у которых прозвучало от 70%.
            Новые исполнители впервые встречаются в сохранённой статистике за
            этот период.
          </p>
          <div className="personal-tools">
            <h2>Прослушивания</h2>
            <label>
              <input type="checkbox" checked={dates} onChange={toggleDates} />{" "}
              Запоминать даты
            </label>
            <button
              disabled={loading}
              onClick={() => {
                if (
                  confirm(
                    "Удалить даты прослушиваний на всех устройствах? История и статистика по дням исчезнут. Лайки и общие счётчики сохранятся.",
                  )
                ) {
                  clearDates();
                  set([]);
                  choose(30);
                  reload((v) => v + 1);
                }
              }}
            >
              Очистить даты
            </button>
          </div>
          <p>
            {dates
              ? "Трек появляется здесь после 30 секунд или половины записи."
              : "Новые прослушивания без дат не попадут в историю и статистику."}
          </p>
          {!loading && !history.length && (
            <p>{filter ? "Нет совпадений" : "За этот период записей нет."}</p>
          )}
          {virtual(history, (e, i) => {
            const t = find(e.item, e.track),
              info = e.item || t;
            return (
              <div key={e.seq}>
                {(!i || day(history[i - 1].at) !== day(e.at)) && (
                  <h3>{day(e.at)}</h3>
                )}
                <div className="personal-row">
                  <time>
                    {new Date(e.at).toLocaleTimeString("ru", {
                      hour: "2-digit",
                      minute: "2-digit",
                    })}
                  </time>
                  <button
                    className="song-link"
                    disabled={!t}
                    onClick={() => t && start([t])}
                  >
                    <Cover t={t} />
                    <b>{info?.title || "Неизвестный трек"}</b>
                    <small>
                      {[info?.artist, info?.album, e.mode, !t && "Недоступно"]
                        .filter(Boolean)
                        .join(" · ")}
                    </small>
                  </button>
                </div>
              </div>
            );
          })}
        </>
      )}
    </section>
  );
}
