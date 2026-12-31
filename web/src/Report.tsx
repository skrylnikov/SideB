import { useState } from "react";
import { Download } from "lucide-react";
import { Cover } from "./Cover";
import { day, type summarize } from "./collection";
import type { Track } from "./player";

type Stats = ReturnType<typeof summarize>;
type Counts = Map<string, number>;
function top(counts: Counts) {
  return [...counts].sort((a, b) => b[1] - a[1]).slice(0, 5);
}

function Ranking({
  title,
  counts,
  earlier,
  covers,
}: {
  title: string;
  counts: Counts;
  earlier?: Counts;
  covers?: Map<string, Track>;
}) {
  const best = top(counts);
  if (!best.length) return null;
  return (
    <div>
      <h3>{title}</h3>
      {best.map(([name, total]) => {
        const diff = total - (earlier?.get(name) || 0);
        return (
          <div className="rank" key={name}>
            {covers && (
              <Cover
                t={covers.get(name)}
                artist={covers.has(name) ? undefined : name}
              />
            )}
            <span title={name}>{name}</span>
            {!!earlier?.size && !!diff && (
              <em data-up={diff > 0}>
                {diff > 0 ? "+" : ""}
                {diff}
              </em>
            )}
            <b>{total}</b>
          </div>
        );
      })}
    </div>
  );
}

function Activity({
  days,
  period,
  since,
}: {
  days: Counts;
  period: number;
  since: number;
}) {
  const [picked, select] = useState("");
  const first = new Date(since);
  if (!period) {
    first.setTime(Date.now());
    first.setDate(first.getDate() - 364);
  }
  const end = period < 0 ? new Date(-period + 1, 0, 1).getTime() : Infinity;
  const cells = [];
  for (
    const d = new Date(first);
    d.getTime() < end && cells.length < (period < 0 ? 366 : period || 365);
    d.setDate(d.getDate() + 1)
  ) {
    const label = day(d.getTime());
    cells.push({ label, count: days.get(label) || 0 });
  }
  const peak = Math.max(1, ...cells.map((c) => c.count));
  const grid = cells.length > 90;
  return (
    <>
      <div className="activity-heading">
        <h3>{!period ? "Последние 365 дней" : "Активность"}</h3>
        <span>
          {picked || "Дней с музыкой · " + cells.filter((c) => c.count).length}
        </span>
      </div>
      <div
        className={grid ? "calendar" : "daily-bars"}
        onPointerLeave={() => select("")}
      >
        {cells.map(({ label, count }, i) => {
          const title = label + " · " + count;
          return (
            <span
              key={label}
              role="img"
              aria-label={title}
              onPointerEnter={() => select(title)}
              onClick={() => select(title)}
              style={{
                background: count ? "var(--orange)" : "var(--line)",
                gridRow:
                  grid && i === 0 ? ((first.getDay() + 6) % 7) + 1 : undefined,
                opacity: grid && count ? 0.32 + (0.68 * count) / peak : 1,
                height: grid ? undefined : Math.max(4, (86 * count) / peak),
              }}
            />
          );
        })}
      </div>
      <div className="activity-dates">
        <span>{cells[0]?.label}</span>
        <span>{cells.at(-1)?.label}</span>
      </div>
    </>
  );
}

function saveCard(stats: Stats, period: string) {
  const canvas = document.createElement("canvas");
  canvas.width = 1080;
  canvas.height = 1350;
  const ctx = canvas.getContext("2d")!;
  const gradient = ctx.createLinearGradient(0, 0, 1080, 820);
  gradient.addColorStop(0, "#ffe3bd");
  gradient.addColorStop(1, "#ff6938");
  ctx.fillStyle = gradient;
  ctx.fillRect(0, 0, 1080, 1350);
  for (let r = 388; r > 0; r -= 5) {
    ctx.beginPath();
    ctx.arc(990, 160, r, 0, Math.PI * 2);
    ctx.fillStyle = r < 138 ? "#ff6938" : r % 2 ? "#161615" : "#262622";
    ctx.fill();
  }
  ctx.beginPath();
  ctx.arc(990, 160, 14, 0, Math.PI * 2);
  ctx.fillStyle = "#191916";
  ctx.fill();
  ctx.fillRect(0, 630, 1080, 720);
  function line(text: string, y: number, size: number, width = 920) {
    ctx.font = "bold " + size + "px Manrope, system-ui";
    ctx.fillText(text, 78, y, width);
  }
  line("SideB", 120, 64);
  line(period, 255, 42, 510);
  line(
    String(stats.timed ? Math.round(stats.seconds / 60) : stats.count),
    435,
    164,
    535,
  );
  line(stats.timed ? "Минуты музыки" : "Прослушивания", 520, 55);
  ctx.fillStyle = "#fbfaf7";
  line("Любимые исполнители", 752, 54);
  top(stats.artists).forEach(([name, count], i) => {
    const y = 860 + i * 94;
    line(String(i + 1).padStart(2, "0"), y, 30);
    ctx.font = "bold 42px Manrope, system-ui";
    ctx.fillText(name, 165, y, 680);
    ctx.textAlign = "right";
    ctx.fillText(String(count), 1000, y, 140);
    ctx.textAlign = "left";
  });
  const a = document.createElement("a");
  a.download = "SideB.png";
  a.href = canvas.toDataURL();
  a.click();
}

export function Report({
  stats,
  period,
  since,
}: {
  stats: Stats;
  period: number;
  since: number;
}) {
  const artists = top(stats.artists);
  const label =
    period < 0
      ? "Итоги " + -period
      : period
        ? "Последние " + period + " дней"
        : "Всё время";
  return (
    <>
      <div className="report-hero">
        <div>
          <div className="report-label">{label}</div>
          <strong>
            {stats.timed
              ? Math.round(stats.seconds / 60).toLocaleString("ru")
              : "—"}{" "}
            <span>мин</span>
          </strong>
          <div className="report-numbers">
            <div>
              <b>{stats.count}</b>прослушиваний
            </div>
            <div>
              <b>{stats.artists.size}</b>исполнителей
            </div>
            <div>
              <b>{stats.discoveries.length}</b>новых
            </div>
          </div>
        </div>
        <div className="report-art" aria-hidden="true">
          {artists
            .slice(0, 3)
            .reverse()
            .map(([artist]) => (
              <Cover
                key={artist}
                t={stats.covers.get(artist)}
                artist={stats.covers.has(artist) ? undefined : artist}
                size={640}
              />
            ))}
        </div>
      </div>
      <div className="report-caption">
        <span>
          Учитываются завершённые треки, прослушанные хотя бы на 70%.{" "}
          {stats.timed < stats.count &&
            "Длительность известна для " +
              stats.timed +
              " из " +
              stats.count +
              "."}
        </span>
        {!!artists.length && (
          <button onClick={() => saveCard(stats, label)}>
            <Download size={16} />
            Карточка PNG
          </button>
        )}
      </div>
      <Activity key={period} days={stats.days} period={period} since={since} />
      <div className="personal-tops">
        <Ranking
          title="Исполнители"
          counts={stats.artists}
          earlier={stats.earlier}
          covers={stats.covers}
        />
        <Ranking title="Треки" counts={stats.titles} />
        <Ranking title="Альбомы" counts={stats.albums} />
      </div>
      {!!stats.earlier.size && (
        <p>
          Рядом с исполнителем показано изменение числа прослушиваний по
          сравнению с{" "}
          {period < 0 ? "прошлым годом" : "предыдущим периодом такой же длины"}.
        </p>
      )}
      <div className="report-tags">
        <Ranking title="Жанры" counts={stats.genres} />
        <Ranking title="Десятилетия" counts={stats.decades} />
      </div>
      {!!stats.discoveries.length && (
        <details>
          <summary>Новые исполнители · {stats.discoveries.length}</summary>
          <p>{stats.discoveries.join(" · ")}</p>
        </details>
      )}
    </>
  );
}
