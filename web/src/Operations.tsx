import { virtual } from "./Virtual";
import { useEffect, useState } from "react";
import { RefreshCw, CircleCheck, TriangleAlert } from "lucide-react";

type Report = {
  counts: Record<string, number>;
  issues: [string, string, string][];
  scan: string;
  enabled: boolean;
  mesh: {
    available: boolean;
    audio: boolean;
    running: boolean;
    done: number;
    total: number;
    pairs: number | null;
    error: string | null;
  };
};
export default function Operations({
  api,
}: {
  api: (path: string, body?: unknown) => Promise<Report>;
}) {
  const [report, setReport] = useState<Report>();
  const [error, setError] = useState("");
  const [busy, setBusy] = useState("");
  const [revision, reload] = useState(0);
  useEffect(() => {
    let alive = true;
    let timer: number;
    async function poll() {
      try {
        const data = await api("operations");
        if (alive) {
          setReport(data);
          setError("");
        }
      } catch {
        if (alive)
          setError("Не удалось обновить статусы. Повторяем подключение…");
      } finally {
        if (alive) timer = window.setTimeout(poll, 3000);
      }
    }
    void poll();
    return () => {
      alive = false;
      clearTimeout(timer);
    };
  }, [revision, api]);
  async function start(path: string) {
    setBusy(path);
    try {
      await api(path, {});
      reload((n) => n + 1);
    } catch (e) {
      setError(String(e));
    } finally {
      setBusy("");
    }
  }
  if (!report)
    return <p role="status">{error || "Проверяем фоновые операции…"}</p>;
  const { mesh, scan, enabled, counts } = report;
  const n = (key: string) => counts[key] ?? 0;
  const total =
    n("color") + n("neutral") + n("missing") + n("error") + n("pending");
  const issues = [...report.issues];
  if (mesh.error) issues.push(["Поиск дублей", "SiftMesh", mesh.error]);
  const tasks = [
    {
      name: "Сканирование библиотеки",
      detail:
        scan === "running" ? "Сканируем папки…" : "Основная папка · " + scan,
      action: "Сканировать",
      path: "scan",
      disabled: scan === "running",
    },
    {
      name: "Цвет обложек",
      detail: `Цвет определён · ${n("color")}　Монохромные · ${n("neutral")}　Без обложки · ${n("missing")}　Ошибки · ${n("error")}　В очереди · ${n("pending")}`,
      done: total - n("pending"),
      max: total,
      action: "Пересчитать цвета",
      path: "operations/colors",
      disabled: !total || !!n("pending"),
    },
    {
      name: "Анализ звука",
      detail: `Есть оценка · ${total - n("waiting") - n("null")}　Без оценки · ${n("null")}　В очереди · ${n("waiting")}`,
      done: total - n("waiting"),
      max: total,
      action: n("null") ? "Повторить ошибки" : "",
      path: "operations/audio",
    },
    {
      name: "Поиск дублей",
      detail: !mesh.available
        ? "Не установлен siftmesh-node"
        : (mesh.running
            ? "Идёт проверка"
            : mesh.error
              ? "Ошибка проверки"
              : mesh.pairs === null
                ? "Ожидает сканирования"
                : `Возможных пар · ${mesh.pairs}`) +
          (mesh.total && mesh.total !== total
            ? " · Состав библиотеки изменился, проверим снова автоматически"
            : "") +
          (!mesh.audio ? " · fpcalc недоступен, без аудиоотпечатков" : ""),
      done: mesh.done,
      max: mesh.total,
    },
    {
      name: "Метаданные и обложки",
      detail: enabled
        ? `Сопоставлено альбомов · ${n("album_matched")}　К проверке · ${n("album_review") + n("album_review_retry")}　Без совпадений · ${n("album_missing")}`
        : "Внешний поиск выключен в настройках библиотеки",
    },
    {
      name: "Загрузки",
      detail: `Активные · ${n("job_active")}　В очереди · ${n("job_queued")}　На паузе · ${n("job_paused")}　Готово · ${n("job_done")}　Ошибки · ${n("job_failed")}`,
    },
  ];
  return (
    <section className="operations">
      <h1>Фоновые операции</h1>
      <p>
        Треков в библиотеке — {total}. Сервер проверяет папки при запуске и
        каждые 15 минут.
      </p>
      {error && <p role="alert">{error}</p>}
      <a
        href="#problems"
        onClick={(e) => {
          e.preventDefault();
          document.getElementById("problems")?.scrollIntoView();
        }}
        className={issues.length ? "warn" : ""}
      >
        {issues.length ? (
          <>
            <TriangleAlert size={18} />
            Проблемы · {issues.length} ↓
          </>
        ) : (
          <>
            <CircleCheck size={18} />
            Ошибок нет
          </>
        )}
      </a>
      <div>
        {tasks.map((t) => (
          <article key={t.name}>
            <div>
              <strong>{t.name}</strong>
              {!!t.max && (
                <span>
                  {t.done} / {t.max}
                </span>
              )}
              {!!t.max && (
                <progress aria-label={t.name} max={t.max} value={t.done} />
              )}
              <p>{t.detail}</p>
            </div>
            {t.action && t.path && (
              <button
                disabled={!!busy || t.disabled}
                onClick={() => start(t.path)}
              >
                <RefreshCw size={15} />
                {t.action}
              </button>
            )}
          </article>
        ))}
      </div>
      <h2 id="problems">Проблемы · {issues.length}</h2>
      {issues.length ? (
        virtual(issues, ([task, item, message], i) => (
          <article key={i}>
            <div>
              <strong>{task}</strong>
              <p>{item}</p>
              <p className="warn">{message}</p>
            </div>
          </article>
        ))
      ) : (
        <p>Активных ошибок нет.</p>
      )}
    </section>
  );
}
