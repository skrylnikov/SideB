import { useEffect, useState } from "react";
import { ArrowRight, Disc3, HardDrive, RefreshCw } from "lucide-react";
import { short, type Config } from "./Community";
import { formatBytes, type Status } from "./Volunteer";

type Neighbor = { peer: string; seen: number; relay: string | null };
type Props = {
  api: (path: string, body?: unknown, signal?: AbortSignal) => Promise<any>;
  search: () => void;
  storage: () => void;
};
const number = (n?: number | null) => n?.toLocaleString("ru-RU") ?? "—";

export function MeshMap({ api, search, storage }: Props) {
  const [node, setNode] = useState<Status>();
  const [contacts, setContacts] = useState<Neighbor[]>();
  const [routes, showRoutes] = useState(true);
  const [report, setReport] = useState<Config["report"]>();
  const [error, fail] = useState("");
  const [at, stamp] = useState<Date>();
  const [refresh, update] = useState(0);
  const [focus, select] = useState("");
  useEffect(() => {
    const abort = new AbortController();
    let timer: number;
    let nextReport = 0;
    async function read() {
      const publications = Date.now() >= nextReport;
      const signal = AbortSignal.any([
        abort.signal,
        AbortSignal.timeout(10000),
      ]);
      const [local, shared] = await Promise.allSettled([
        api("siftmesh/volunteer", undefined, signal),
        publications
          ? api("siftmesh/community?map=true", undefined, signal)
          : undefined,
      ]);
      if (abort.signal.aborted) return;
      const problems = [];
      if (local.status === "fulfilled") {
        setNode(local.value);
        stamp(new Date());
      } else problems.push("Узел не ответил.");
      if (publications) {
        if (shared.status === "fulfilled") {
          setReport(shared.value.report);
          setContacts(shared.value.neighbors ?? undefined);
          // Older servers only return publication reports.
          if (!("neighbors" in shared.value)) nextReport = Date.now() + 30000;
        } else problems.push("Не удалось обновить сведения о хранителях.");
      }
      fail(problems.join(" "));
      timer = window.setTimeout(read, 10000);
    }
    void read();
    return () => {
      abort.abort();
      clearTimeout(timer);
    };
  }, [api, refresh]);

  const holders = report?.holders ?? [];
  const neighbors = node?.running ? contacts : undefined;
  const network = !!neighbors && routes;
  const points = network ? neighbors : holders;
  const picked = points.find((h) => h.peer === focus) ?? points[0];
  const status = !node
    ? "Нет данных"
    : !node.enabled
      ? "Хранение выключено"
      : !node.available
        ? "Core v2 недоступен"
        : !node.running
          ? "Ожидание запуска"
          : (neighbors?.length ?? node.peers) || node.bridges?.length
            ? "В сети"
            : "Поиск соседей";
  return (
    <section className="mesh-map">
      <div className="mesh-head">
        <div>
          <h3>Сеть Core v2</h3>
          <span className="map-time">
            {at
              ? "Мой узел · " + at.toLocaleTimeString("ru")
              : error
                ? "Нет ответа"
                : "Получаем состояние сети…"}
          </span>
        </div>
        <button
          className="map-reload"
          aria-label="Обновить карту"
          onClick={() => update((n) => n + 1)}
        >
          <RefreshCw size={15} /> Обновить
        </button>
      </div>
      {error && (
        <p role="alert">
          {error} {at && "Часть данных могла устареть."}
        </p>
      )}
      {node?.error && <p role="alert">{node.error}</p>}
      {report?.error && (
        <p role="alert">
          Синхронизация публикаций прервалась. Показан последний отчёт.
        </p>
      )}
      {(node || report) && (
        <>
          <div className="map-strip">
            <div>
              <b>{number(neighbors?.length ?? node?.peers)}</b>
              <span>Недавние соседи</span>
            </div>
            <div>
              <b>{number(node?.source?.indexed ?? report?.indexed)}</b>
              <span>Треки в индексе</span>
            </div>
            <div>
              <b>{number(report?.replicated)}</b>
              <span>С двумя копиями</span>
            </div>
            <div>
              <b>{number(node?.cards)}</b>
              <span>Чужие карточки</span>
            </div>
          </div>
          {node?.running && node.bridges && (
            <details className="map-bridges">
              <summary>
                Бриджи метаданных · {number(node.bridges.length)} · Издания на
                узле · {number(node.editions)}
              </summary>
              {node.bridges.length ? (
                node.bridges.map((peer) => <code key={peer}>{peer}</code>)
              ) : (
                <p>
                  Пока нет объявлений. Сохранённые издания доступны и без
                  бриджей.
                </p>
              )}
            </details>
          )}
          {neighbors && (
            <div className="mesh-modes">
              <button
                aria-pressed={network}
                className={network ? "selected" : ""}
                onClick={() => showRoutes(true)}
              >
                Соседи
              </button>
              <button
                aria-pressed={!network}
                className={!network ? "selected" : ""}
                onClick={() => showRoutes(false)}
              >
                Хранители
              </button>
            </div>
          )}
          <div className="map-frame">
            <div className="map-circuit">
              {network ? (
                <div className="map-source">
                  <HardDrive size={36} />
                  <strong>Мой узел</strong>
                  <span>{status}</span>
                </div>
              ) : (
                <div className="map-source">
                  <Disc3 size={36} />
                  <strong>Мои публикации</strong>
                  <span>
                    {node?.source?.mode === "off"
                      ? "Выключены"
                      : report?.author
                        ? short(report.author)
                        : "Нет отчёта"}
                  </span>
                  {!!node?.source?.withdrawing && (
                    <span>К отзыву · {node.source.withdrawing}</span>
                  )}
                </div>
              )}
              {points.length ? (
                <div className="map-branches">
                  {points.map((h) => (
                    <button
                      key={h.peer}
                      className="map-holder"
                      aria-pressed={picked?.peer === h.peer}
                      onClick={() => select(h.peer)}
                    >
                      <HardDrive size={17} />
                      <span>{short(h.peer)}</span>
                      <b>
                        {"seen" in h
                          ? h.relay
                            ? "Реле"
                            : "Напрямую"
                          : number(h.confirmed)}
                      </b>
                    </button>
                  ))}
                </div>
              ) : (
                <p>
                  {network
                    ? "За последние две минуты контактов не было."
                    : report
                      ? "Проверок хранения пока нет."
                      : "Нет данных о хранителях."}
                </p>
              )}
            </div>
            {picked &&
              ("seen" in picked ? (
                <div className="map-inspector">
                  <strong>
                    Последний контакт ·{" "}
                    {new Date(picked.seen).toLocaleTimeString("ru")}
                  </strong>
                  <code>{picked.peer}</code>
                  {picked.relay ? (
                    <code>Реле · {picked.relay}</code>
                  ) : (
                    <span>Прямое соединение</span>
                  )}
                </div>
              ) : (
                <div className="map-inspector">
                  <strong>
                    Подтверждённые копии · {number(picked.confirmed)}
                  </strong>
                  <code>{picked.peer}</code>
                  <span>
                    {picked.checked
                      ? (picked.result === "valid"
                          ? "Копия прочитана"
                          : picked.result === "miss"
                            ? "Нет ответа"
                            : "Расхождение") +
                        " · " +
                        new Date(picked.checked).toLocaleString("ru")
                      : "Проверки ещё не было"}
                  </span>
                </div>
              ))}
          </div>
          <p>
            {network
              ? "Показаны контакты за последние две минуты и маршрут последнего обмена."
              : "Число рядом с хранителем показывает, сколько копий треков он подтвердил."}
          </p>
          <div className="mesh-head map-foot">
            <div>
              <strong>Мой узел · {status}</strong>
              {node && (
                <p>
                  {formatBytes(node.bytes)} из{" "}
                  {formatBytes(node.quota_mib * 1024 ** 2)} · Обслужено запросов
                  · {number(node.served)}
                </p>
              )}
            </div>
            <button onClick={storage}>
              Настройки узла <ArrowRight size={16} />
            </button>
            <button onClick={search}>
              К поиску <ArrowRight size={16} />
            </button>
          </div>
        </>
      )}
    </section>
  );
}
