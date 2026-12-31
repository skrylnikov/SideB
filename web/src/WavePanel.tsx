import { Menu } from "@mantine/core";
import { virtual } from "./Virtual";
import { WaveControls, IndexProgress } from "./WaveControls";
import { Turntable } from "./Turntable";
import { effects, toggleEffects } from "./stylus";
import { useStore } from "@nanostores/react";
import { useMemo, useState, type CSSProperties } from "react";
import {
  SlidersHorizontal,
  ChevronDown,
  Heart,
  Pause,
  Play,
  Shuffle,
  SkipForward,
  EyeOff,
  RotateCcw,
  AudioLines,
  Radio,
  Disc3,
  Globe,
} from "lucide-react";
import {
  volume,
  favorites,
  toggleAlbum,
  reasons,
  learner,
  soundIndex,
  resetLearning,
  rememberDates,
  toggleDates,
  clearDates,
  library,
  playable,
  playableById,
  networkAvailable,
  albumShares,
  type Track,
  networkEnabled,
  networkState,
  fetchingTrack,
  toggleNetwork,
  queue,
  index,
  playing,
  wave,
  tune,
  move,
  shuffle,
  toggle,
  taste,
  like,
  hide,
} from "./player";
import { albumId, identity, edition, modes } from "./wave";

function hash(str: string) {
  let x = 0;
  for (const c of str) x = (Math.imul(x, 31) + c.charCodeAt(0)) >>> 0;
  return x;
}
const wax = ["Коллекционный", "По обложке", "По звучанию", "Чёрный"];
export function WavePanel({
  openAlbum,
}: {
  openAlbum: (track: Track) => void;
}) {
  const shares = useStore(albumShares);
  const model = useStore(learner),
    analysis = useStore(soundIndex);
  const [options, showOptions] = useState(false);
  const [reset, askReset] = useState(false);
  const soundOn = useStore(effects);
  const all = useStore(playable),
    byId = useStore(playableById),
    available = useStore(networkAvailable),
    enabled = useStore(networkEnabled),
    status = useStore(networkState),
    loading = useStore(fetchingTrack);
  const tracks = useStore(library),
    q = useStore(queue),
    i = useStore(index),
    on = useStore(playing),
    mode = useStore(wave),
    profile = useStore(taste);
  const [finish, setFinish] = useState(
    localStorage.getItem("sideb.wax") || wax[0],
  );
  const albums = useStore(favorites),
    why = useStore(reasons),
    dates = useStore(rememberDates);
  const [confirmClear, confirm] = useState(false);
  const [broken, setBroken] = useState("");
  const [showHidden, expand] = useState(false);
  const t =
    byId.get(q[i]) ||
    tracks.find((t) => !profile[identity(t)]?.hidden) ||
    tracks[0];
  const next = mode ? byId.get(q[i + 1]) : undefined;
  const album = t ? albumId(t) : "SideB";
  const cover =
    t && (t.cover ? t : tracks.find((a) => a.cover && albumId(a) === album));
  const seed = hash(album);
  const pendingCover = cover && cover.coverState == null;
  const pigment = cover?.coverHue ?? (t ? seed % 360 : 15);
  const favorite = albums.includes(album);
  const style = t ? edition(t, profile, favorite) : "Классика";
  const rating = t && profile[identity(t)];
  const sound = t?.energy;
  const kind =
    finish === wax[0]
      ? style
      : finish === wax[3]
        ? "Классика"
        : finish === wax[2] && sound == null
          ? sound === null
            ? "Нет оценки"
            : "Анализ…"
          : "Цветной";
  const angle =
    finish === wax[2] && sound != null
      ? 218 + Math.min(1, sound * 1.65) * 165
      : pigment;
  const vinyl =
    (pendingCover && finish !== wax[2] && kind !== "Золото") ||
    kind === "Классика" ||
    kind === "Анализ…" ||
    kind === "Нет оценки"
      ? "#171719"
      : kind === "Золото"
        ? "#c79a39"
        : "hsl(" + angle + " 73% 41%)";
  const hidden = useMemo(
    () => all.filter((t) => profile[identity(t)]?.hidden),
    [all, profile],
  );
  const source =
    cover?.id && cover.id !== broken
      ? "/api/tracks/" + cover.id + "/cover?size=640"
      : null;
  const analyzed = tracks.some((a) => a.energy != null);
  const pending = tracks.some((a) => a.energy === undefined);
  return (
    <section
      className="station"
      aria-label="Моя волна"
      style={
        {
          "--h": pigment,
          "--cover-saturation": pendingCover ? "0%" : "91%",
        } as CSSProperties
      }
    >
      <header>
        <Turntable
          album={album}
          track={q[i]}
          duration={t?.duration || 0}
          playing={on}
          kind={kind}
          paint={
            {
              "--wax": vinyl,
              "--turn": (seed % 360) + "deg",
              "--h": pigment,
            } as CSSProperties
          }
        >
          {source && cover ? (
            <img
              key={source}
              alt={"Обложка " + (t?.album || "альбома")}
              src={source}
              onError={() => setBroken(cover.id)}
            />
          ) : (
            <span>B</span>
          )}
        </Turntable>
        <div className="intro">
          <small>
            <AudioLines size={16} />
            {loading
              ? "ЗАГРУЖАЕМ ТРЕК"
              : mode
                ? on
                  ? "В ЭФИРЕ"
                  : "НА ПАУЗЕ"
                : "ПЕРСОНАЛЬНОЕ РАДИО"}
          </small>
          <h1>Моя волна</h1>
          <div className="wave-start">
            <button
              className="listen"
              disabled={!tracks.length}
              onClick={() => (mode ? toggle() : tune(modes[0]))}
            >
              {mode && on ? <Pause size={17} /> : <Play size={17} />}
              {mode && on ? "Пауза волны" : mode ? "Продолжить" : "Слушать"}
            </button>
            <Menu position="bottom-start" shadow="sm">
              <Menu.Target>
                <button
                  className="wave-mode"
                  aria-label="Режим волны"
                  disabled={!tracks.length}
                >
                  {mode || modes[0]} <ChevronDown size={15} />
                </button>
              </Menu.Target>
              <Menu.Dropdown>
                {modes.map((m) => (
                  <Menu.Item
                    key={m}
                    aria-pressed={mode === m}
                    disabled={
                      !tracks.length ||
                      (!analyzed && (m === "Спокойнее" || m === "Бодрее"))
                    }
                    title={
                      !analyzed && (m === "Спокойнее" || m === "Бодрее")
                        ? pending
                          ? "Идёт анализ звучания"
                          : "Нет оценки звучания"
                        : undefined
                    }
                    onClick={() => tune(m)}
                  >
                    {m}
                  </Menu.Item>
                ))}
                <Menu.Item
                  disabled={!tracks.length}
                  onClick={() => tune(modes[0], true)}
                >
                  <AudioLines size={17} />
                  Встряхнуть
                </Menu.Item>
              </Menu.Dropdown>
            </Menu>
            <button
              className="wave-options-toggle"
              aria-label="Настройки волны"
              title="Настройки волны"
              aria-expanded={options}
              aria-controls="wave-tools"
              onClick={() => showOptions(!options)}
            >
              <SlidersHorizontal size={17} />
            </button>
          </div>
        </div>
      </header>
      {t && (mode || options) && (
        <div className="wave-song">
          <div className="wave-info">
            <b>{t.title}</b>
            <small>{[t.artist, t.album].filter(Boolean).join(" · ")}</small>
            {mode && why[t.id] && (
              <div className="wave-why">
                {loading
                  ? t.origin
                    ? t.origin + " · Получаем трек по BitTorrent v2"
                    : "Подготовка звука"
                  : why[t.id]}
              </div>
            )}
          </div>
          <div className="reactions">
            <button
              aria-pressed={!!rating?.liked}
              onClick={() => like(t)}
              aria-label="Нравится"
              title="Нравится"
            >
              <Heart fill={rating?.liked ? "currentColor" : "none"} />
            </button>
            <button
              aria-label="Пропустить"
              title="Пропустить"
              disabled={!mode && i >= q.length - 1}
              onClick={() => move(1)}
            >
              <SkipForward />
            </button>
            <button
              aria-label={
                rating?.hidden ? "Вернуть в волну" : "Скрыть из волны"
              }
              title={rating?.hidden ? "Вернуть в волну" : "Скрыть из волны"}
              onClick={() => hide(t)}
            >
              {rating?.hidden ? <RotateCcw /> : <EyeOff />}
            </button>
          </div>
        </div>
      )}
      {next?.origin && (
        <button className="mesh-next" onClick={() => move(1)}>
          <Radio size={15} />{" "}
          <span>
            Дальше с {next.origin} · {next.artist} — {next.title}
          </span>
          <SkipForward size={15} />
        </button>
      )}
      <div id="wave-tools" hidden={!options}>
        {t && (
          <div className="wax-tools">
            <label>
              <Disc3 size={17} />
              <select
                aria-label="Винил"
                value={finish}
                onChange={(e) => {
                  setFinish(e.target.value);
                  localStorage.setItem("sideb.wax", e.target.value);
                }}
              >
                {wax.map((w) => (
                  <option key={w}>{w}</option>
                ))}
              </select>
            </label>
            <small>
              {kind}
              {(finish === wax[0] || finish === wax[1]) &&
                kind !== "Классика" &&
                kind !== "Золото" &&
                (pendingCover
                  ? " · определяем цвет"
                  : cover?.coverHue != null
                    ? " · цвет обложки"
                    : cover?.coverState === "error"
                      ? " · ошибка цвета"
                      : " · цвет альбома")}
              {finish === wax[2] && sound != null
                ? " · " + (sound < 0.4 ? "спокойнее" : "бодрее")
                : ""}
            </small>
            {t.album && (
              <button
                aria-pressed={favorite}
                onClick={() => toggleAlbum(album)}
              >
                <Heart size={14} fill={favorite ? "currentColor" : "none"} />
                Любимый альбом
              </button>
            )}
            {available !== false && !t.origin && (
              <button
                className="publication-link"
                aria-haspopup="dialog"
                onClick={() => openAlbum(t)}
              >
                <Globe size={15} />
                {shares[t.id] ? "Моя раздача" : "Опубликовать альбом"}
              </button>
            )}
          </div>
        )}
        <div className="station-links">
          <button disabled={!tracks.length} onClick={() => shuffle()}>
            <Shuffle size={16} />
            Перемешать всё
          </button>
          <button
            aria-pressed={soundOn}
            onClick={() => toggleEffects(volume.get())}
          >
            <AudioLines size={16} />
            Скретч {soundOn ? "вкл." : "выкл."}
          </button>
          {available && (
            <button
              aria-pressed={enabled}
              onClick={toggleNetwork}
              title="Добавлять в волну похожие треки с другой ноды"
            >
              <Radio size={16} /> SiftMesh ·{" "}
              {enabled ? (mode && status) || "вкл." : "выкл."}
            </button>
          )}
          {!!hidden.length && (
            <button
              aria-expanded={showHidden}
              onClick={() => expand(!showHidden)}
            >
              Скрытые · {hidden.length}
            </button>
          )}
        </div>
        <WaveControls track={t} />
        <details className="listening" onToggle={() => confirm(false)}>
          <summary>Как подбирается музыка</summary>
          <p>
            Волна учитывает лайки, повторные прослушивания, дослушивания и
            скрытия. Быстрые пропуски влияют только на текущую волну. Два подряд
            меняют направление. Модель и предпочтения сохраняются на сервере
            SideB.
          </p>
          {available && (
            <p>
              С включённым SiftMesh волна сравнивает звучание в обеих
              библиотеках. Для воспроизведения загружается один трек из
              альбомного торрента v2. Публичная DHT видит IP и хеш раздачи.
            </p>
          )}
          <p>
            Учтено реакций · {model.count}{" "}
            {analysis
              ? " · Звук проанализирован для " + analysis.ids.length + " треков"
              : " · Используем теги, энергию и историю"}
          </p>
          <IndexProgress />
          {model.count > 0 && (
            <p>
              {reset ? (
                <>
                  <button
                    onClick={() => {
                      resetLearning();
                      askReset(false);
                    }}
                  >
                    Сбросить обучение
                  </button>{" "}
                  <button onClick={() => askReset(false)}>Отмена</button>
                </>
              ) : (
                <button onClick={() => askReset(true)}>
                  Начать обучение заново…
                </button>
              )}
            </p>
          )}
          <p>Сброс обучения сохранит лайки, скрытые треки и историю.</p>
          <label>
            <input type="checkbox" checked={dates} onChange={toggleDates} />{" "}
            Запоминать дату последнего прослушивания
          </label>
          <p>
            Даты сохраняются в базе SideB. Через семь дней трек сможет попасть в
            «Давно не слушал». Очистка удалит даты на всех устройствах и
            сохранит лайки, счётчики и отметки о прослушивании.
          </p>
          {confirmClear ? (
            <>
              <button
                onClick={() => {
                  clearDates();
                  confirm(false);
                }}
              >
                Удалить даты
              </button>{" "}
              <button onClick={() => confirm(false)}>Отмена</button>
            </>
          ) : (
            <button onClick={() => confirm(true)}>Очистить даты…</button>
          )}
        </details>
        {showHidden &&
          virtual(hidden, (h) => (
            <button className="result" key={h.id} onClick={() => hide(h)}>
              <RotateCcw size={15} /> Вернуть · {h.artist} — {h.title}
            </button>
          ))}
      </div>
    </section>
  );
}
