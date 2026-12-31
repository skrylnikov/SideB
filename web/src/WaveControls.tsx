import { virtual } from "./Virtual";
import { useStore } from "@nanostores/react";
import { useState } from "react";
import { contexts, lessArtists, rememberDates, taste } from "./listener";
import {
  waveStats,
  activity,
  discovery,
  adjustDiscovery,
  setActivity,
  reduceArtist,
  steer,
  snooze,
  clearSteering,
  excluded,
  focusTrack,
  mood,
  indexStatus,
  playable,
  wave,
  type Track,
} from "./player";
import {
  activities,
  situation,
  identity,
  artistKey,
  type Activity,
} from "./wave";

export function IndexProgress() {
  const info = useStore(indexStatus);
  const recent = useStore(waveStats);
  const count = recent.length;
  const percent = (n: number) => Math.round((n * 100) / count) + "%";
  return (
    <>
      {!!count && (
        <p>
          Рекомендации в этой вкладке · {count} последних запусков. Быстрые
          пропуски · {percent(recent.filter((t) => t.result === "skip").length)}
          . Дослушивания ·{" "}
          {percent(recent.filter((t) => t.result === "finish").length)}. Повторы
          · {percent(count - new Set(recent.map((t) => t.id)).size)}. Новые
          записи · {percent(recent.filter((t) => t.fresh).length)}.
        </p>
      )}
      <Progress info={info} />
    </>
  );
}
function Progress({ info }: { info: ReturnType<typeof indexStatus.get> }) {
  switch (info.stage) {
    case "dsp":
    case "clap":
      return (
        <p role="status">
          Обновляем {info.stage.toUpperCase()} · {info.done} из {info.total}
        </p>
      );
    case "partial":
    case "ready":
      return (
        <p>
          DSP · {info.done} из {info.total} · CLAP Music · {info.clap}
          {!!info.failures &&
            " · Ошибок: " + info.failures + ". Повтор через 5 минут."}
        </p>
      );
    case "error":
      return (
        <p role="alert">
          Не удалось обновить индекс. Повтор через 5 минут. Подробности в
          операциях.
        </p>
      );
    case "off":
      return <p>Автоматический анализ выключен.</p>;
    default:
      return null;
  }
}

export function WaveControls({ track }: { track?: Track }) {
  const ratio = useStore(discovery),
    choice = useStore(activity),
    dates = useStore(rememberDates);
  const mode = useStore(wave),
    models = useStore(contexts),
    less = useStore(lessArtists);
  const temporary = useStore(excluded),
    focus = useStore(focusTrack),
    energy = useStore(mood);
  const profile = useStore(taste),
    tracks = useStore(playable);
  const [open, expand] = useState(false);
  const key = situation(choice, dates);
  const count = key ? (models[key]?.count ?? 0) : 0;
  const artist = track && artistKey(track);
  const delayed = Object.entries(profile).filter(
    ([, p]) => (p.snoozedUntil ?? 0) > Date.now(),
  );
  return (
    <details
      className="listening wave-controls"
      onToggle={(e) => expand(e.currentTarget.open)}
    >
      <summary>
        Настроить волну{ratio != null ? " · Открытия " + ratio + "%" : ""}
        {choice !== "general" ? " · " + activities[choice] : ""}
      </summary>
      {open && (
        <>
          <div className="wave-options">
            <div>
              <label>
                Доля открытий · {ratio === null ? "авто" : ratio + "%"}
                <input
                  aria-label="Доля открытий"
                  type="range"
                  min="0"
                  max="100"
                  step="5"
                  value={ratio ?? 50}
                  onChange={(e) => adjustDiscovery(Number(e.target.value))}
                />
              </label>
              <div className="wave-scale">
                <span>Знакомое</span>
                <button onClick={() => adjustDiscovery(null)}>Авто</button>
                <span>Новое</span>
              </div>
              <p>
                В режиме «Для меня» задаёт вероятность выбора незнакомой записи.
                Если подходящих треков мало, доля может отличаться.
              </p>
            </div>
            <div>
              <label>
                Контекст
                <select
                  aria-label="Контекст"
                  value={choice}
                  onChange={(e) => setActivity(e.target.value as Activity)}
                >
                  {Object.entries(activities).map(([v, label]) => (
                    <option key={v} value={v}>
                      {label}
                    </option>
                  ))}
                </select>
              </label>
              <p>
                {key
                  ? ({
                      ...activities,
                      morning: "Утро",
                      day: "День",
                      evening: "Вечер",
                      night: "Ночь",
                    }[key] ?? activities[choice]) +
                    " · " +
                    (count >= 8
                      ? "Персональная модель, реакций " + count
                      : "Общий профиль до 8 реакций · " + count + " из 8")
                  : choice === "clock"
                    ? "Даты выключены, используется общий профиль."
                    : "Используются реакции во всех контекстах."}
              </p>
            </div>
          </div>
          {mode && track && (
            <>
              <b>Текущий трек · {track.title}</b>
              <div className="wave-actions">
                <button onClick={() => steer(track, "later")}>Не сейчас</button>
                <button onClick={() => steer(track, "week")}>
                  Не включать неделю
                </button>
                <button
                  aria-pressed={focus?.id === track.id}
                  onClick={() => steer(track, "sound")}
                >
                  Больше такого звучания
                </button>
                {artist && track.artist && !Object.hasOwn(less, artist) && (
                  <button onClick={() => reduceArtist(artist, track.artist)}>
                    Меньше исполнителя
                  </button>
                )}
                <button
                  disabled={track.energy == null && energy == null}
                  aria-pressed={energy != null}
                  onClick={() => steer(track, "mood")}
                >
                  {energy != null
                    ? "Отпустить настроение"
                    : "Сохранить настроение"}
                </button>
              </div>
            </>
          )}
          {(!!temporary.size || focus || energy != null) && (
            <p>
              {[
                temporary.size
                  ? "Отложено до конца сессии · " + temporary.size
                  : "",
                focus ? "Ближе к «" + focus.title + "»" : "",
                energy != null
                  ? "Энергия · " + Math.round(energy * 100) + "%"
                  : "",
              ]
                .filter(Boolean)
                .join(" · ")}{" "}
              <button onClick={clearSteering}>
                Сбросить временные настройки
              </button>
            </p>
          )}
          {virtual(Object.entries(less), ([id, name]) => (
            <p key={id}>
              Реже · {name}{" "}
              <button onClick={() => reduceArtist(id, name)}>Отменить</button>
            </p>
          ))}
          {virtual(delayed, ([id, p]) => (
            <p key={id}>
              {tracks.find((t) => identity(t) === id)?.title ||
                "Недоступная запись"}{" "}
              · до {new Date(p.snoozedUntil!).toLocaleDateString("ru")}{" "}
              <button onClick={() => snooze(id, 0)}>Вернуть</button>
            </p>
          ))}
          <a href="#lab">Сравнить подборки вслепую</a>
        </>
      )}
    </details>
  );
}
