import { Copies } from "./Copies";
import { virtual } from "./Virtual";
import { useEffect, useRef, useState, type ReactNode } from "react";
import { useStore } from "@nanostores/react";
import {
  Button,
  Checkbox,
  Modal,
  NativeSelect,
  PasswordInput,
} from "@mantine/core";
import {
  AudioLines,
  Database,
  Copy,
  Globe,
  Headphones,
  KeyRound,
  Network,
  Tags,
} from "lucide-react";
import { configure, defaults, quality } from "./quality";
import { playing, toggle } from "./player";
import { chain, type Stage } from "./TrackActions";

type Api = (path: string, body?: unknown, signal?: AbortSignal) => Promise<any>;
type Profiles = {
  compact: null;
  standard: true;
  original: boolean;
  artwork?: boolean;
  small_pieces?: boolean;
};
type PublishState = {
  enabled: boolean;
  pending: number;
  publishing: boolean;
  settings: { auto: boolean; profiles: Profiles };
};
type Saved = {
  id: string;
  title: string;
  state: string;
  lineage?: Stage[];
};
const states: Record<string, string> = {
  queued: "В очереди",
  working: "Загрузка и обработка",
  retry: "Повтор через 10 минут",
  saved: "В библиотеке",
  missing: "Оригинал недоступен",
  limited: "Сохранена доступная версия",
  waiting: "Ждём лучшую версию",
};
const rates = (values: number[]) =>
  values.map((v) => ({
    label: v ? "Opus " + v + " кбит/с" : "Оригинал",
    value: String(v),
  }));

type Utp = { fast_start: boolean; hybrid: boolean };
function TorrentSettings({ api }: { api: Api }) {
  const [state, show] = useState<{ settings: Utp; restart: boolean }>();
  const [error, fail] = useState("");
  const [busy, wait] = useState(false);
  useEffect(() => {
    const request = new AbortController();
    api("settings/utp", undefined, request.signal)
      .then(show)
      .catch(() => {
        if (!request.signal.aborted) fail("Не удалось получить настройки µTP.");
      });
    return () => request.abort();
  }, [api]);
  async function save(change: Partial<Utp>) {
    if (!state || busy) return;
    wait(true);
    fail("");
    try {
      show(await api("settings/utp", { ...state.settings, ...change }));
    } catch {
      fail("Не удалось сохранить настройки µTP.");
    } finally {
      wait(false);
    }
  }
  return (
    <div className="settings-card">
      <h3>Соединения µTP</h3>
      {state ? (
        <>
          <Checkbox
            label="Быстрый старт µTP"
            description="Ускоряет обмен первыми пакетами. В начале соединения может вырасти нагрузка на сеть."
            checked={state.settings.fast_start}
            disabled={busy}
            onChange={(e) => save({ fast_start: e.target.checked })}
          />
          <Checkbox
            label="Гибридная отдача µTP · эксперимент"
            description="При потерях или росте задержки сервер может перейти с CUBIC на BBR. Это может замедлить другие загрузки в сети."
            checked={state.settings.hybrid}
            disabled={busy}
            onChange={(e) => save({ hybrid: e.target.checked })}
          />
          {state.restart && (
            <p role="status">
              Изменения сохранены. Перезапустите сервер SideB, чтобы применить
              их.
            </p>
          )}
        </>
      ) : (
        !error && <p role="status">Загружаем настройки…</p>
      )}
      {error && <p role="alert">{error}</p>}
      <p>
        Размер частей для новых раздач можно выбрать в разделе{" "}
        <a href="#settings/publication">Публикация</a>.
      </p>
    </div>
  );
}

function Publication({ api }: { api: Api }) {
  const [state, show] = useState<PublishState>();
  const [error, fail] = useState("");
  const [note, notify] = useState("");
  const [busy, wait] = useState(false);
  useEffect(() => {
    let alive = true;
    const load = () =>
      api("siftmesh/albums", undefined, AbortSignal.timeout(6000))
        .then((data) => {
          if (!alive) return;
          show(data);
          fail("");
        })
        .catch(() => {
          if (alive) fail("Не удалось получить настройки публикации.");
        });
    void load();
    const timer = setInterval(load, 5000);
    return () => {
      alive = false;
      clearInterval(timer);
    };
  }, []);
  async function save(change: { auto?: boolean; profiles?: Profiles }) {
    if (!state || busy) return;
    const next = {
      auto: change.auto ?? state.settings.auto,
      profiles: change.profiles ?? state.settings.profiles,
    };
    wait(true);
    fail("");
    notify("");
    try {
      show(
        await api("siftmesh/albums/settings", {
          auto: next.auto,
          profiles: { ...next.profiles, standard: true, compact: null },
        }),
      );
      if (change.auto) notify("Автоматическая публикация включена.");
    } catch (e) {
      fail(e instanceof Error ? e.message : "Не удалось сохранить настройки.");
    } finally {
      wait(false);
    }
  }
  async function publishAll() {
    if (!state || busy) return;
    wait(true);
    fail("");
    notify("");
    try {
      show(await api("siftmesh/albums/publish-all", {}));
      notify("Публикация запущена в фоне.");
    } catch (e) {
      fail(e instanceof Error ? e.message : "Не удалось запустить публикацию.");
    } finally {
      wait(false);
    }
  }
  const profiles = state?.settings.profiles;
  return (
    <div className="settings-card">
      <h3>Раздача альбомов</h3>
      {!state && (
        <p role="status">{error || "Проверяем настройки публикации…"}</p>
      )}
      {state && !state.enabled && (
        <p>Публикация альбомов в этой установке не настроена.</p>
      )}
      {state && state.enabled && profiles && (
        <>
          <p>
            Для стриминга в раздачу входят версии Opus 160 и 64 кбит/с. Любой
            пир с хешем раздачи может скачать файлы через BitTorrent v2.
          </p>
          <Checkbox
            label="Включить также исходные FLAC"
            disabled={busy}
            checked={profiles.original}
            onChange={(e) =>
              save({ profiles: { ...profiles, original: e.target.checked } })
            }
          />
          <Checkbox
            label="Включать обложки и миниатюры в новые раздачи"
            description="Подтверждаю право на распространение обложек. Настройка действует и при автоматической публикации."
            disabled={busy}
            checked={!!profiles.artwork}
            onChange={(e) =>
              save({ profiles: { ...profiles, artwork: e.target.checked } })
            }
          />
          <Checkbox
            label="Части по 32 КиБ для новых раздач"
            description="Плеер может начать раньше. Для альбомов с аудио более 384 МиБ останутся части по 256 КиБ. Опубликованные раздачи не изменятся."
            disabled={busy}
            checked={!!profiles.small_pieces}
            onChange={(e) =>
              save({
                profiles: { ...profiles, small_pieces: e.target.checked },
              })
            }
          />
          <Checkbox
            label="Автоматически публиковать альбомы и фото исполнителей"
            disabled={busy}
            checked={state.settings.auto}
            onChange={(e) => save({ auto: e.target.checked })}
          />
          <p>
            SideB перекодирует и раздаст альбомы в BitTorrent. Для исполнителей
            из раздаваемых альбомов уже найденные и новые фото из Яндекс Музыки
            попадут в отдельные публичные раздачи. При выключении остановится
            раздача автоматически добавленных фото. Подтверждаю право на
            распространение музыки и фотографий.
          </p>
          {state.pending > 0 ? (
            <Button
              variant="light"
              leftSection={<Globe size={16} />}
              loading={busy || state.publishing}
              onClick={publishAll}
            >
              Опубликовать всё
            </Button>
          ) : state.publishing ? (
            <p role="status">Готовим раздачи…</p>
          ) : (
            <p>Все подходящие альбомы уже опубликованы.</p>
          )}
          {state.publishing && state.pending > 0 && (
            <p role="status">Публикуем альбомы · осталось {state.pending}</p>
          )}
          {note && <p role="status">{note}</p>}
        </>
      )}
      {error && state && <p role="alert">{error}</p>}
    </div>
  );
}

type RuTrackerStatus = { configured: boolean; stored: boolean };

function RuTrackerSettings({ api }: { api: Api }) {
  const [state, show] = useState<RuTrackerStatus>();
  const [cookie, setCookie] = useState("");
  const [busy, wait] = useState(false);
  const [error, fail] = useState("");
  const [note, notify] = useState("");
  useEffect(() => {
    let alive = true;
    api("settings/rutracker")
      .then((data) => alive && show(data))
      .catch(() => alive && fail("Не удалось получить настройки RuTracker."));
    return () => {
      alive = false;
    };
  }, [api]);
  async function save() {
    if (busy || !cookie.trim()) return;
    wait(true);
    fail("");
    notify("");
    try {
      await api("settings/rutracker", { cookie });
      setCookie("");
      show(await api("settings/rutracker"));
      notify("Cookie сохранено.");
    } catch (e) {
      fail(e instanceof Error ? e.message : "Не удалось сохранить Cookie.");
    } finally {
      wait(false);
    }
  }
  return (
    <div className="settings-card">
      <h3>Cookie RuTracker</h3>
      <p>
        Скопируйте Cookie из браузера, где выполнен вход на rutracker.org, и
        вставьте строку целиком. Сервер использует её для поиска раздач и
        получения magnet-ссылок. Значение хранится в базе и не показывается.
      </p>
      {state && (
        <p role="status">
          {state.configured
            ? state.stored
              ? "Cookie сохранено в настройках сервера."
              : "RuTracker настроен через переменные окружения."
            : "Cookie не задано."}
        </p>
      )}
      <PasswordInput
        label="Cookie"
        placeholder="bb_session=…"
        autoComplete="off"
        value={cookie}
        onChange={(e) => setCookie(e.currentTarget.value)}
        disabled={busy}
      />
      <Button mt="sm" loading={busy} disabled={!cookie.trim()} onClick={save}>
        Сохранить
      </Button>
      {note && <p role="status">{note}</p>}
      {error && <p role="alert">{error}</p>}
    </div>
  );
}

function AudioComparison() {
  const [lab, open] = useState<"standard" | "mp3" | false>(false);
  const [note, setNote] = useState("");
  const frame = useRef<HTMLIFrameElement>(null);
  useEffect(() => {
    function apply(e: MessageEvent) {
      if (
        !lab ||
        e.source !== frame.current?.contentWindow ||
        e.origin !== location.origin
      )
        return;
      if (lab === "mp3" && e.data?.type === "sideb-economy") {
        configure({ library: 160, economy: true, original: false });
        open(false);
        setNote(
          "Включена экономичная стратегия с Opus 160 для новых сохранений.",
        );
        return;
      }
      if (lab !== "standard" || e.data?.type !== "sideb-quality") return;
      const rate = (v: string) =>
        v === "FLAC" ? 0 : Number(v.replace(/^Opus/, ""));
      const stream = rate(e.data.stream),
        library = rate(e.data.library);
      if (
        ![0, 128, 160].includes(library) ||
        ![0, 32, 48, 64, 80, 96, 128, 160].includes(stream)
      )
        return;
      configure({
        stream,
        library,
        weak: Math.min(stream || 48, 48),
        original: !!e.data.original,
      });
      open(false);
      setNote("Выбор применён на этом устройстве.");
    }
    window.addEventListener("message", apply);
    return () => window.removeEventListener("message", apply);
  }, [lab]);
  return (
    <>
      <div className="settings-card">
        <h3>Подобрать качество на слух</h3>
        <p>
          До пяти треков из твоей библиотеки. Сравни 30 секунд оригинала и Opus
          без подсказок. Лучше всего подходят FLAC от 32 секунд.
        </p>
        <div className="settings-actions">
          <Button
            leftSection={<Headphones size={18} />}
            onClick={() => {
              if (playing.get()) toggle();
              open("standard");
            }}
          >
            Начать сравнение
          </Button>
          <Button
            variant="subtle"
            onClick={() => {
              if (playing.get()) toggle();
              open("mp3");
            }}
          >
            Сравнить MP3 и Opus 160
          </Button>
        </div>
        {note && <p role="status">{note}</p>}
      </div>
      <Modal
        opened={!!lab}
        onClose={() => open(false)}
        fullScreen
        title="Подбор качества"
        padding={0}
      >
        {lab && (
          <iframe
            ref={frame}
            title="Сравнение звука"
            src={
              lab === "mp3" ? "/api/quality/lab?source=mp3" : "/api/quality/lab"
            }
            style={{
              display: "block",
              width: "100%",
              height: "calc(100dvh - 60px)",
              border: 0,
            }}
          />
        )}
      </Modal>
    </>
  );
}

function Playback() {
  const q = useStore(quality);
  const [reset, setReset] = useState(false);
  return (
    <>
      <div className="settings-card">
        <h3>Качество потока</h3>
        <NativeSelect
          label="Режим"
          data={[
            { value: "auto", label: "Автоматически" },
            { value: "normal", label: "Обычная сеть" },
            { value: "stream", label: "Мобильная сеть" },
            { value: "weak", label: "Слабая сеть" },
            { value: "original", label: "Оригинал, если доступен" },
          ]}
          value={q.play}
          onChange={(e) => configure({ play: e.target.value })}
        />
        <p>
          В обычной сети играют локальные оригиналы и сетевые треки в качестве
          библиотеки. Если браузер не сообщает тип сети, включи экономию
          вручную.
        </p>
        <div className="settings-grid">
          <NativeSelect
            label="Мобильная сеть"
            data={rates([32, 48, 64, 80, 96, 128, 160, 0])}
            value={q.stream}
            onChange={(e) => configure({ stream: +e.target.value })}
          />
          <NativeSelect
            label="Слабая сеть"
            data={rates([32, 48, 64])}
            value={q.weak}
            onChange={(e) => configure({ weak: +e.target.value })}
          />
        </div>
        <Checkbox
          label="Учитывать скорость источника при выборе подходящей версии"
          checked={q.fast}
          onChange={(e) => configure({ fast: e.target.checked })}
        />
      </div>
      <div className="settings-card">
        <h3>Переходы между треками</h3>
        <Checkbox
          checked={q.gapless}
          label="Без пауз внутри альбома"
          onChange={(e) => configure({ gapless: e.target.checked })}
        />
        <NativeSelect
          mt="md"
          label="Плавный переход в волне"
          data={[0, 2, 4, 6, 8].map((n) => ({
            value: String(n),
            label: n ? n + " сек" : "Выключен",
          }))}
          value={String(q.crossfade)}
          onChange={(e) => configure({ crossfade: Number(e.target.value) })}
        />
        <p>
          Плеер начинает воспроизведение потоком и готовит переход в фоне. Для
          перехода следующая запись должна быть в библиотеке. Поддерживаются
          FLAC, Ogg Opus и MP3. При перемешивании настройка «Без пауз» не
          действует.
        </p>
      </div>
      <Button variant="default" onClick={() => setReset(true)}>
        Сбросить настройки звука
      </Button>
      <Modal
        opened={reset}
        onClose={() => setReset(false)}
        title="Сбросить настройки звука?"
        centered
      >
        <p>
          Параметры воспроизведения и хранения в этом браузере вернутся к
          стандартным.
        </p>
        <div className="settings-actions">
          <Button variant="default" onClick={() => setReset(false)}>
            Отмена
          </Button>
          <Button
            onClick={() => {
              configure(defaults);
              setReset(false);
            }}
          >
            Сбросить
          </Button>
        </div>
      </Modal>
    </>
  );
}

function Storage({ api }: { api: Api }) {
  const q = useStore(quality);
  const [jobs, setJobs] = useState<Saved[]>();
  const [error, setError] = useState(false);
  useEffect(() => {
    const controller = new AbortController();
    let timer: ReturnType<typeof setTimeout>;
    async function load() {
      try {
        const data = await api("siftmesh/saved", undefined, controller.signal);
        if (!controller.signal.aborted) {
          setJobs(data);
          setError(false);
        }
      } catch {
        if (!controller.signal.aborted) setError(true);
      }
      if (!controller.signal.aborted) timer = setTimeout(load, 5000);
    }
    void load();
    return () => {
      controller.abort();
      clearTimeout(timer);
    };
  }, [api]);
  return (
    <>
      <div className="settings-card">
        <h3>Сохранение из SiftMesh</h3>
        <NativeSelect
          label="Стратегия хранения"
          value={!q.library ? "archive" : q.economy ? "economy" : "careful"}
          data={[
            { value: "careful", label: "Бережная" },
            { value: "economy", label: "Экономичная" },
            { value: "archive", label: "Архивная" },
          ]}
          onChange={(e) => {
            const mode = e.target.value;
            configure({
              library: mode === "archive" ? 0 : q.library || 160,
              economy: mode === "economy",
              original: mode !== "archive" && q.original,
            });
          }}
        />
        <p>
          {!q.library
            ? "Сохраняем только опубликованный оригинал без перекодирования. Если его нет, можно дождаться появления в сети."
            : q.economy
              ? "Из FLAC создаём Opus. Исходные MP3 и AAC от 240 кбит/с заменяем копией в Opus только при экономии от 25%. Повторное сжатие может ухудшить звук."
              : "Из FLAC создаём Opus. MP3, AAC и Opus сохраняем без повторного сжатия."}
        </p>
        {!!q.library && (
          <NativeSelect
            label="Качество библиотеки"
            data={rates([160, 128])}
            value={q.library}
            onChange={(e) => configure({ library: +e.target.value })}
          />
        )}
        {!!q.library && (
          <Checkbox
            label="Дополнительно сохранить исходный FLAC, если доступен"
            checked={q.original}
            onChange={(e) => configure({ original: e.target.checked })}
          />
        )}
        <Checkbox
          label="Искать лучшую версию в фоне для новых сохранений"
          checked={q.upgrade}
          onChange={(e) => configure({ upgrade: e.target.checked })}
        />
      </div>
      <div className="settings-card">
        <h3>Очередь сохранений</h3>
        {error ? (
          <p role="status">
            Очередь SiftMesh недоступна. Повторяем подключение…
          </p>
        ) : !jobs ? (
          <p role="status">Загружаем очередь…</p>
        ) : !jobs.length ? (
          <p>Очередь пока пуста.</p>
        ) : (
          virtual(jobs, (j) => (
            <p key={j.id}>
              {j.title} · {states[j.state] || j.state}
              {j.lineage?.length ? " · " + chain(j.lineage) : ""}
            </p>
          ))
        )}
      </div>
    </>
  );
}

const sections = [
  {
    id: "playback",
    label: "Воспроизведение",
    scope: "В этом браузере · со следующего трека",
    icon: AudioLines,
  },
  {
    id: "storage",
    label: "Хранение",
    scope: "Параметры браузера · для новых сохранений из SiftMesh",
    icon: Database,
  },
  {
    id: "duplicates",
    label: "Дубли",
    scope: "Медиатека на этом сервере",
    icon: Copy,
  },
  { id: "metadata", label: "Метаданные", scope: "На этом сервере", icon: Tags },
  {
    id: "rutracker",
    label: "RuTracker",
    scope: "На этом сервере",
    icon: KeyRound,
  },
  {
    id: "ztorrent",
    label: "Z-Torrent",
    scope: "На этом сервере · после перезапуска",
    icon: Network,
  },
  {
    id: "publication",
    label: "Публикация",
    scope: "На этом сервере",
    icon: Globe,
  },
  {
    id: "comparison",
    label: "Проверка звука",
    scope: "Результат можно применить в этом браузере",
    icon: Headphones,
  },
];

export default function SettingsPage({
  api,
  refresh,
  hash,
  metadata,
}: {
  api: Api;
  hash: string;
  refresh: () => Promise<void>;
  metadata: ReactNode;
}) {
  const current =
    sections.find(({ id }) => hash === "#settings/" + id) ?? sections[0];
  return (
    <section className="settings-page" aria-labelledby="settings-title">
      <h1 id="settings-title">Настройки</h1>
      <div className="settings-layout">
        <nav className="settings-nav" aria-label="Разделы настроек">
          {sections.map(({ id, label, icon: Icon }) => (
            <a
              key={id}
              href={"#settings/" + id}
              aria-current={current.id === id ? "page" : undefined}
            >
              <Icon size={18} aria-hidden="true" />
              {label}
            </a>
          ))}
        </nav>
        <section
          className="settings-content"
          aria-labelledby="settings-section"
        >
          <h2 id="settings-section">{current.label}</h2>
          <p className="settings-scope">{current.scope}</p>
          {current.id === "playback" && <Playback />}
          {current.id === "storage" && <Storage api={api} />}
          {current.id === "duplicates" && (
            <Copies api={api} refresh={refresh} />
          )}
          {current.id === "metadata" && (
            <div className="settings-card">
              <h3>Данные об альбомах</h3>
              {metadata}
            </div>
          )}
          {current.id === "rutracker" && <RuTrackerSettings api={api} />}
          {current.id === "ztorrent" && <TorrentSettings api={api} />}
          {current.id === "publication" && <Publication api={api} />}
          {current.id === "comparison" && <AudioComparison />}
        </section>
      </div>
    </section>
  );
}
