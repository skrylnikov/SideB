import { useEffect, useRef, useState } from "react";
import { useStore } from "@nanostores/react";
import { Select, Button, Group } from "@mantine/core";
import { Pause, Play } from "lucide-react";
import {
  indexStatus,
  personalization,
  learner,
  library,
  taste,
  favorites,
  volume,
  playing,
  toggle,
  type Track,
} from "./player";
import { identity, recommendNext } from "./wave";

type Index = { ids: string[]; rankings: Record<string, number[][]> };
type Side = { method: string; tracks: Track[] };
type Vote = {
  at: number;
  seed: string;
  sides: string[];
  winner: string;
  picks: string[][];
};
const wave = "Моя волна",
  personal = "С настройками",
  baseline = "Общая модель",
  tie = "Ничья",
  key = "sideb.lab.v1";
const title = (t: Track) => [t.artist, t.title].filter(Boolean).join(" — ");
function picks(data: Index, pool: Track[], seed: Track, method: string): Side {
  const byId = new Map(pool.map((t) => [t.id, t]));
  const order = data.rankings[method]?.[data.ids.indexOf(seed.id)];
  const ranked =
    order?.map((i) => byId.get(data.ids[i])).filter((t): t is Track => !!t) ??
    pool;
  const tracks: Track[] = [];
  for (let i = 0; i < 5; i++) {
    const recent = [seed, ...tracks];
    const allowed = ranked.filter(
      (t) =>
        !recent.some(
          (r) =>
            identity(r) === identity(t) ||
            (r.album && r.album === t.album) ||
            title(r).toLowerCase() === title(t).toLowerCase(),
        ) && tracks.filter((r) => r.artist === t.artist).length < 2,
    );
    const next =
      method === wave || method === personal || method === baseline
        ? recommendNext(
            allowed,
            "Для меня",
            taste.get(),
            recent,
            new Set(),
            false,
            {
              favorites: new Set(favorites.get()),
              ...(method === wave ? {} : { sound: data, model: learner.get() }),
              ...(method === personal ? personalization() : {}),
            },
          )?.track
        : allowed[0];
    if (!next) break;
    tracks.push(next);
  }
  return { method, tracks };
}

export default function ListeningLab() {
  const [data, setData] = useState<Index>(),
    [error, fail] = useState(false);
  const revision = useStore(indexStatus).revision;
  const tracks = useStore(library),
    profile = useStore(taste);
  useEffect(() => {
    const c = new AbortController();
    fetch("/api/lab", { cache: "no-store", signal: c.signal })
      .then((r) => r.json())
      .then((d) => {
        if (!c.signal.aborted) {
          fail(false);
          setData(d);
        }
      })
      .catch(() => {
        if (!c.signal.aborted) fail(true);
      });
    return () => c.abort();
  }, [revision]);
  const ids = new Set(data?.ids);
  const pool = tracks.filter(
    (t) =>
      ids.has(t.id) &&
      !profile[identity(t)]?.hidden &&
      (profile[identity(t)]?.snoozedUntil ?? 0) <= Date.now(),
  );
  return (
    <section className="lab">
      <h1>Сравнение подборок</h1>
      {error ? (
        <p>
          Индекс пока недоступен. Статус обновления виден в разделе «Как
          подбирается музыка».
        </p>
      ) : !data ? (
        <p>Загружаем подборки…</p>
      ) : pool.length < 6 ? (
        <p>Недостаточно доступных записей.</p>
      ) : (
        <Session key={revision} data={data} pool={pool} />
      )}
    </section>
  );
}
function Session({ data, pool }: { data: Index; pool: Track[] }) {
  const methods = [wave, baseline, personal, ...Object.keys(data.rankings)];
  const [pair, setPair] = useState(methods.slice(-2));
  const [seed, setSeed] = useState(
    () => pool[Math.floor(Math.random() * pool.length)],
  );
  const [votes, save] = useState<Vote[]>(() => {
    try {
      return JSON.parse(localStorage.getItem(key) || "[]");
    } catch {
      return [];
    }
  });
  const results = votes.filter((v) => pair.every((m) => v.sides.includes(m)));
  function next() {
    const fresh = pool.filter(
      (t) => t.id !== seed.id && !results.some((v) => v.seed === t.id),
    );
    const other = fresh.filter((t) => t.artist !== seed.artist);
    const options = other.length
      ? other
      : fresh.length
        ? fresh
        : pool.filter((t) => t.id !== seed.id);
    setSeed(options[Math.floor(Math.random() * options.length)]);
  }
  function record(v: Vote) {
    const all = [...votes, v];
    localStorage.setItem(key, JSON.stringify(all));
    save(all);
  }
  return (
    <>
      <p>
        Какую пятёрку хочется слушать дальше? Стороны меняются случайно.
        Названия алгоритмов откроются после голоса.
      </p>
      <div className="labControls">
        <Select
          label="Стартовый трек"
          searchable
          allowDeselect={false}
          value={seed.id}
          limit={40}
          data={pool.map((t) => ({ value: t.id, label: title(t) }))}
          onChange={(id) => setSeed(pool.find((t) => t.id === id) ?? seed)}
        />
        <Select
          label="Сравнить"
          allowDeselect={false}
          data={methods.flatMap((m, i) =>
            methods.slice(i + 1).map((n) => m + " × " + n),
          )}
          value={pair.join(" × ")}
          onChange={(v) => v && setPair(v.split(" × "))}
        />
      </div>
      <Round
        key={JSON.stringify([seed.id, pair])}
        {...{ seed, pair, data, pool, next, record }}
      />
      <footer>
        Голосов в этом браузере за эту пару · {results.length}
        <Group mt="xs">
          {[...pair, tie].map((name) => (
            <b key={name}>
              {name} · {results.filter((v) => v.winner === name).length}
            </b>
          ))}
          {results.length > 0 && (
            <a
              download="sideb-votes.json"
              href={
                "data:application/json;charset=utf-8," +
                encodeURIComponent(JSON.stringify(results))
              }
            >
              Скачать оценки
            </a>
          )}
        </Group>
      </footer>
    </>
  );
}
function Round({
  seed,
  pair,
  data,
  pool,
  next,
  record,
}: {
  seed: Track;
  pair: string[];
  data: Index;
  pool: Track[];
  next: () => void;
  record: (v: Vote) => void;
}) {
  const [sides] = useState(() =>
    (Math.random() < 0.5 ? pair : [...pair].reverse()).map((m) =>
      picks(data, pool, seed, m),
    ),
  );
  const [winner, voted] = useState(""),
    [active, setActive] = useState(""),
    [heard, listen] = useState<string[]>([]),
    [error, fail] = useState("");
  const audio = useRef<HTMLAudioElement>(null);
  useEffect(() => {
    const a = audio.current!;
    const off = volume.subscribe((v) => (a.volume = v / 100));
    const stop = playing.listen((on) => {
      if (on) a.pause();
    });
    return () => {
      off();
      stop();
      a.onplaying = a.onerror = a.ontimeupdate = null;
      a.pause();
      a.removeAttribute("src");
      a.load();
    };
  }, []);
  function play(t: Track, id: string) {
    const a = audio.current!;
    if (active === id) {
      a.pause();
      return;
    }
    if (playing.get()) toggle();
    fail("");
    a.src = "/api/tracks/" + t.id + "/audio";
    a.currentTime = t.duration * 0.5 - 10;
    a.onerror = () => {
      if (!a.hasAttribute("src")) return;
      if (a.src.endsWith("/audio")) {
        a.src = "/api/tracks/" + t.id + "/mp3";
        a.currentTime = t.duration * 0.5 - 10;
        a.play().catch(() => fail("Не удалось воспроизвести фрагмент"));
      } else fail("Не удалось воспроизвести фрагмент");
    };
    a.onplaying = () => {
      setActive(id);
      listen((old) => (old.includes(id[0]) ? old : [...old, id[0]]));
    };
    a.ontimeupdate = () => {
      const elapsed = a.currentTime - (t.duration * 0.5 - 10);
      a.parentElement?.style.setProperty(
        "--progress",
        Math.max(0, elapsed * 5) + "%",
      );
      if (!a.paused && elapsed >= 20) {
        a.pause();
        const following = sides[Number(id[0])]?.tracks[Number(id[1]) + 1];
        if (following) play(following, id[0] + (Number(id[1]) + 1));
      }
    };
    a.play().catch((e) => {
      if (e.name === "NotAllowedError")
        fail("Не удалось воспроизвести фрагмент");
    });
  }
  function row(t: Track, id: string) {
    const Icon = active === id ? Pause : Play;
    return (
      <button
        key={id}
        className={active === id ? "audition active" : "audition"}
        onClick={() => play(t, id)}
      >
        <Icon size={17} fill="currentColor" />
        <span>
          <b>{t.title}</b>
          <small>{t.artist}</small>
        </span>
      </button>
    );
  }
  function vote(name: string) {
    record({
      at: Date.now(),
      seed: seed.id,
      sides: sides.map((s) => s.method),
      winner: name,
      picks: sides.map((s) => s.tracks.map((t) => t.id)),
    });
    voted(name);
  }
  const ready =
    heard.includes("0") &&
    heard.includes("1") &&
    sides.every((s) => s.tracks.length === 5);
  return (
    <>
      <audio ref={audio} onPause={() => setActive("")} />
      <div className="labSeed">
        {row(seed, "s")}
        <small>
          По 20 секунд из середины трека · очередь и вкусы сохранятся
        </small>
      </div>
      {error && <p role="alert">{error}</p>}
      <div className="labSides">
        {sides.map((s, i) => (
          <article key={i}>
            <h3>
              {i ? "Б" : "А"} {winner && " · " + s.method}{" "}
              {winner === s.method && " ✓"}
            </h3>
            {s.tracks.map((t, j) => row(t, String(i) + j))}
          </article>
        ))}
      </div>
      {sides.some((s) => s.tracks.length < 5) ? (
        <p>
          Для полной пятёрки не хватает разных альбомов. Выберите другой трек.
        </p>
      ) : (
        !winner && !ready && <p>Послушайте обе стороны, чтобы проголосовать.</p>
      )}
      <Group mt="md" gap="xs">
        {winner ? (
          <b>{winner === tie ? tie : "Выбрано · " + winner}</b>
        ) : (
          [sides[0].method, tie, sides[1].method].map((m, i) => (
            <Button
              key={m}
              disabled={!ready}
              variant={i === 1 ? "default" : "filled"}
              onClick={() => vote(m)}
            >
              {["За А", tie, "За Б"][i]}
            </Button>
          ))
        )}
        <Button variant="light" ml="auto" onClick={next}>
          {winner ? "Следующий раунд" : "Пропустить"}
        </Button>
      </Group>
    </>
  );
}
