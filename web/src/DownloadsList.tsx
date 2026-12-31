import { lookup } from "./collection";
import { Cover } from "./Cover";
import { useStore } from "@nanostores/react";
import { library, type Track } from "./player";
import { useMemo, useState } from "react";
import { Virtuoso } from "react-virtuoso";
import {
  ArrowDown,
  ArrowUp,
  Users,
  Radio,
  Pause,
  Play,
  RotateCw,
} from "lucide-react";
import { formatBytes } from "./Volunteer";

const labels = {
  queued: "В очереди",
  active: "Подключение",
  failed: "Ошибка",
  paused: "Пауза",
  done: "В библиотеке",
  skipped: "Уже в библиотеке",
};

const phases = {
  search: "Поиск пиров",
  metadata: "Получение метаданных",
  registration: "Ожидание регистрации",
  checking: "Проверка файлов",
  selection: "Сверка с библиотекой",
  indexing: "Добавление в библиотеку",
};

type Transfer =
  | {
      phase: keyof typeof phases;
      attempt?: number;
    }
  | {
      phase: "transfer";
      attempt: number;
      verified: number;
      total: number;
      down: number;
      up: number;
      peers: number;
      seeds: number;
      idle: number;
      incoming?: number;
      requests?: number;
    };

export type Job = {
  track?: string | null;
  id: string;
  status: keyof typeof labels;
  name: string;
  progress: number;
  attempt?: number;
  format: string;
  quality: string;
  error?: string;
  transfer?: Transfer | null;
};

const rate = (bytes: number) => formatBytes(bytes) + "/с";
function eta(seconds: number) {
  if (seconds < 60) return Math.ceil(seconds) + " с";
  if (seconds < 3600) return Math.ceil(seconds / 60) + " мин";
  return (
    Math.floor(seconds / 3600) +
    " ч " +
    Math.floor((seconds % 3600) / 60) +
    " мин"
  );
}
function phase(j: Job) {
  const t = j.transfer;
  if (!t) return labels[j.status];
  if (t.phase !== "transfer") return phases[t.phase];
  if (t.down) return "Загрузка";
  if (t.idle >= 30) return "Без прогресса " + eta(t.idle);
  return t.peers ? "Ожидание данных" : "Поиск пиров";
}

function DownloadRow({
  j,
  action,
  track,
}: {
  j: Job;
  track?: Track;
  action: (j: Job) => void;
}) {
  const t = j.transfer?.phase === "transfer" ? j.transfer : null;
  const pause = j.status === "queued" || j.status === "active";
  const failed = j.status === "failed";
  const Icon = pause ? Pause : failed ? RotateCw : Play;
  const label = pause ? "Пауза" : failed ? "Повторить" : "Продолжить";
  const progress =
    j.transfer?.phase === "indexing"
      ? 100
      : t?.total
        ? Math.floor((1000 * t.verified) / t.total) / 10
        : j.progress;
  const name = j.name || j.id;
  const attempt = j.transfer?.attempt ?? j.attempt ?? 1;
  return (
    <article className="dl-row" data-state={j.status}>
      <Cover t={track} />
      <div className="dl-body">
        <div className="dl-name">
          <b title={name}>{name}</b>
          {j.status !== "skipped" && (
            <strong>{progress.toLocaleString("ru")}%</strong>
          )}
        </div>
        <div className="dl-detail">
          <span>{phase(j)}</span>
          {attempt > 1 && (j.status === "active" || j.status === "queued") && (
            <span>
              {j.status === "queued" ? "Следующая попытка" : "Попытка"}{" "}
              {attempt}
            </span>
          )}
          {j.format && (
            <span>
              {j.format} {j.quality}
            </span>
          )}
          {t && (
            <span>
              {formatBytes(t.verified)} из {formatBytes(t.total)}
            </span>
          )}
          {t && t.down > 0 && t.total > t.verified && (
            <span>Осталось ≈ {eta((t.total - t.verified) / t.down)}</span>
          )}
        </div>
        {(t || j.status === "paused" || failed) && (
          <progress aria-label={name} max={100} value={progress} />
        )}
        {t && (
          <details>
            <summary>Скорость и пиры</summary>
            <div className="dl-stats">
              <span aria-label={"Скачивание " + rate(t.down)}>
                <ArrowDown />
                {rate(t.down)}
              </span>
              <span aria-label={"Отдача " + rate(t.up)}>
                <ArrowUp />
                {rate(t.up)}
              </span>
              <span>Пиры {t.peers}</span>
              <span>Из них сидов {t.seeds}</span>
              {t.incoming != null && <span>Входящих {t.incoming}</span>}
              {t.requests != null && <span>Запросов блоков {t.requests}</span>}
            </div>
          </details>
        )}
        {failed && j.error && <div className="dl-error">{j.error}</div>}
      </div>
      {(pause || failed || j.status === "paused") && (
        <button
          className="dl-action"
          title={label}
          aria-label={label + " · " + name}
          onClick={() => action(j)}
        >
          <Icon size={16} />
        </button>
      )}
    </article>
  );
}

export type Uploads = {
  albums: number;
  up: number;
  peers: number;
  bytes: number;
  incoming: number;
  requests: number;
};

export function DownloadsList({
  uploads,
  jobs,
  action,
}: {
  uploads?: Uploads;
  jobs: Job[];
  action: (j: Job) => void;
}) {
  const tracks = useStore(library);
  const find = useMemo(() => lookup(tracks), [tracks]);
  const [height, setHeight] = useState(680);
  const [filter, setFilter] = useState("Все");
  let down = 0,
    up = 0,
    peers = 0,
    seeds = 0;
  const groups: Record<string, Job[]> = {
    Все: jobs,
    Активные: [],
    "В очереди": [],
    Пауза: [],
    Ошибки: [],
    Готово: [],
  };
  for (const j of jobs) {
    const t = j.transfer;
    if (t?.phase === "transfer") {
      down += t.down;
      up += t.up;
      peers += t.peers;
      seeds += t.seeds;
    }
    const group = {
      active: "Активные",
      queued: "В очереди",
      paused: "Пауза",
      failed: "Ошибки",
      done: "Готово",
      skipped: "Готово",
    }[j.status];
    groups[group].push(j);
  }
  const visible = groups[filter];
  return (
    <section className="dl" aria-label="Торренты">
      <div className="dl-summary">
        <div>
          <span>
            <ArrowDown />
            Скачивание
          </span>
          <strong>{rate(down)}</strong>
        </div>
        <div>
          <span>
            <ArrowUp />
            Отдача загрузок
          </span>
          <strong>{rate(up)}</strong>
        </div>
        <div>
          <span>
            <Users />
            Пиры
          </span>
          <strong>{peers}</strong>
        </div>
        <div>
          <span>
            <Radio />
            Из них сидов
          </span>
          <strong>{seeds}</strong>
        </div>
      </div>
      <div className="dl-published">
        <strong>Раздачи альбомов</strong>
        {uploads ? (
          <>
            <span>Альбомов {uploads.albums}</span>
            <span>Отдача {rate(uploads.up)}</span>
            <span>
              Пиров {uploads.peers} · входящих {uploads.incoming}
            </span>
            <span title="С начала текущих раздач">
              Отдано {formatBytes(uploads.bytes)} · запросов блоков{" "}
              {uploads.requests}
            </span>
          </>
        ) : (
          <span>Статистика недоступна</span>
        )}
      </div>
      <div className="dl-filters">
        {Object.entries(groups).map(([name, items]) => (
          <button
            key={name}
            aria-pressed={name === filter}
            onClick={() => setFilter(name)}
          >
            {name} <span>{items.length}</span>
          </button>
        ))}
      </div>
      {visible.length ? (
        <Virtuoso
          key={filter}
          className="dl-list"
          data={visible}
          computeItemKey={(_, j) => j.id}
          defaultItemHeight={80}
          totalListHeightChanged={setHeight}
          style={{
            height: Math.max(82, height + 2),
            maxHeight: "min(58vh, 680px)",
          }}
          increaseViewportBy={200}
          itemContent={(_, j) => (
            <DownloadRow
              j={j}
              track={j.track ? find(null, j.track) : undefined}
              action={action}
            />
          )}
        />
      ) : (
        <p>
          {jobs.length
            ? "Здесь пока нет загрузок"
            : "Добавьте magnet или выберите раздачу в поиске RuTracker."}
        </p>
      )}
    </section>
  );
}
