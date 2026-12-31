import { type Track } from "./player";
import { api, run } from "./api";
import { useState, useRef, useEffect } from "react";
import { ArrowUpRight, ArrowDownToLine } from "lucide-react";
import { Button, Modal, Checkbox, TextInput } from "@mantine/core";
import { virtual } from "./Virtual";

type Match = Pick<
  Track,
  "artist" | "title" | "album" | "recording" | "release" | "credits"
> & {
  date: string;
  url: string;
  size?: string | null;
  seeds?: number | null;
  peers?: number | null;
  format?: string | null;
};

type LibraryMatch = {
  total: number;
  owned: number;
  upgrade: number;
  partial: number;
  ownedAlbums: string[];
};

type TopicRow = {
  id: number;
  title: string;
  url: string;
  size?: string | null;
  seeds?: number | null;
  peers?: number | null;
  artist?: string | null;
  album?: string | null;
  year?: string | null;
  format?: string | null;
  quality?: string | null;
  library?: LibraryMatch | null;
};

type TopicDetails = {
  id: number;
  title: string;
  url: string;
  artist?: string | null;
  album?: string | null;
  year?: string | null;
  genre?: string | null;
  country?: string | null;
  duration?: string | null;
  label?: string | null;
  format?: string | null;
  quality?: string | null;
  tracks: string[];
  magnet?: string | null;
  library?: LibraryMatch | null;
};

let topicQueue = Promise.resolve();

function loadTopic(id: number): Promise<TopicDetails> {
  const load = topicQueue.then(
    async () => (await api("search/rutracker/topic?t=" + id)) as TopicDetails,
  );
  topicQueue = load.then(
    () => undefined,
    () => undefined,
  );
  return load;
}

function TopicCard({ topic: m }: { topic: TopicRow }) {
  const [details, setDetails] = useState<TopicDetails | null>(null);
  const [loading, setLoading] = useState(true);
  const [error, setError] = useState("");
  const [attempt, retry] = useState(0);
  const [confirm, asking] = useState(false);
  const [ok, check] = useState(false);
  const [adding, busy] = useState(false);
  const [added, done] = useState(false);
  const ref = useRef<HTMLDivElement>(null);
  const [visible, show] = useState(false);
  useEffect(() => {
    const element = ref.current;
    if (!element || visible) return;
    const observer = new IntersectionObserver(
      (entries) => {
        if (entries.some((entry) => entry.isIntersecting)) {
          show(true);
          observer.disconnect();
        }
      },
      { rootMargin: "300px" },
    );
    observer.observe(element);
    return () => observer.disconnect();
  }, [visible]);
  useEffect(() => {
    if (!visible) return;
    let live = true;
    setLoading(true);
    setError("");
    loadTopic(m.id)
      .then((d) => live && setDetails(d))
      .catch(
        (e) =>
          live &&
          setError(
            e instanceof Error ? e.message : "Не удалось загрузить подробности",
          ),
      )
      .finally(() => live && setLoading(false));
    return () => {
      live = false;
    };
  }, [visible, m.id, attempt]);
  const d = details;
  const artist = d?.artist || m.artist;
  const album = d?.album || m.album;
  const year = d?.year || m.year;
  const format = d?.format || m.format;
  const quality = d?.quality || m.quality;
  const summary = [artist, album, year].filter(Boolean).join(" · ");
  const props = [
    d?.genre,
    d?.country,
    d?.duration && `Длительность: ${d.duration}`,
    d?.label,
    format,
    quality,
    m.size,
    m.seeds != null ? `Сиды: ${m.seeds}` : null,
    m.peers != null ? `Личеры: ${m.peers}` : null,
  ].filter(Boolean);
  const magnet = d?.magnet;
  const lib = d?.library ?? m.library ?? undefined;
  const fullyOwned = !!lib && lib.total > 0 && lib.owned === lib.total;
  return (
    <div className="topic" ref={ref}>
      <div className="topic-head">
        <div>
          <a
            className="topic-title"
            href={m.url}
            target="_blank"
            rel="noreferrer"
          >
            {d?.title || m.title} <ArrowUpRight size={16} />
          </a>
          {summary && <small>{summary}</small>}
          {props.length > 0 && <small>{props.join(" · ")}</small>}
          {lib && lib.owned > 0 && (
            <div className={"topic-match" + (fullyOwned ? " owned" : "")}>
              {fullyOwned
                ? "Уже есть в библиотеке"
                : `Уже есть: ${lib.owned} из ${lib.total}`}
            </div>
          )}
          {lib && lib.total > 0 && lib.owned === 0 && lib.partial > 0 && (
            <div className="topic-match">Часть треков уже есть</div>
          )}
          {lib &&
            lib.total > 0 &&
            lib.owned === 0 &&
            lib.partial === 0 &&
            lib.upgrade > 0 && (
              <div className="topic-match">
                Есть в библиотеке, но качество ниже
              </div>
            )}
          {lib && lib.total > 1 && lib.ownedAlbums.length > 0 && (
            <details className="topic-owned">
              <summary>Уже есть в библиотеке: {lib.ownedAlbums.length}</summary>
              <div className="tracklist">
                {lib.ownedAlbums.map((name, i) => (
                  <div key={i}>{name}</div>
                ))}
              </div>
            </details>
          )}
        </div>
        <Button
          size="compact-sm"
          leftSection={<ArrowDownToLine size={16} />}
          disabled={!magnet || added || fullyOwned}
          onClick={() => asking(true)}
        >
          {added ? "В очереди" : fullyOwned ? "Уже есть" : "Скачать"}
        </Button>
      </div>
      {loading && <small>Загружаем подробности…</small>}
      {error && (
        <small>
          Не удалось загрузить подробности.{" "}
          <button
            className="link"
            type="button"
            onClick={() => retry((n) => n + 1)}
          >
            Повторить
          </button>
        </small>
      )}
      {!loading && !error && d && !magnet && (
        <small>Magnet в теме не найден.</small>
      )}
      {d && d.tracks.length > 0 && (
        <details>
          <summary>Треки ({d.tracks.length})</summary>
          <div className="tracklist">
            {virtual(d.tracks, (track, i) => (
              <div key={i}>{track}</div>
            ))}
          </div>
        </details>
      )}
      <Modal opened={confirm} onClose={() => asking(false)} title={m.title}>
        <p>Добавить раздачу в очередь загрузок?</p>
        <Checkbox
          checked={ok}
          onChange={(e) => check(e.target.checked)}
          label="У меня есть право скачать и раздавать этот материал"
        />
        <Button
          mt="md"
          loading={adding}
          disabled={!ok || !magnet}
          onClick={() => {
            if (!magnet) return;
            busy(true);
            run(async () => {
              try {
                await api("jobs", {
                  magnet,
                  authorized: ok,
                  format: d?.format || m.format || "",
                  quality: d?.quality || m.quality || "",
                });
                done(true);
                asking(false);
                check(false);
              } finally {
                busy(false);
              }
            });
          }}
        >
          Добавить в очередь
        </Button>
      </Modal>
    </div>
  );
}

export function Lookup({
  provider,
  initial = "",
  choose,
}: {
  provider: string;
  initial?: string;
  choose?: (m: Match) => void;
}) {
  const [q, set] = useState(initial),
    [loading, busy] = useState(false),
    [items, results] = useState<Match[] | null>(null);
  return (
    <>
      <form
        className="flex"
        onSubmit={(e) => {
          e.preventDefault();
          busy(true);
          results(null);
          run(async () => {
            try {
              results(
                await api("search/" + provider + "?q=" + encodeURIComponent(q)),
              );
            } finally {
              busy(false);
            }
          });
        }}
      >
        <TextInput
          required
          placeholder="Исполнитель или название"
          value={q}
          onChange={(e) => set(e.target.value)}
        />
        <Button loading={loading} type="submit">
          Найти
        </Button>
      </form>
      {loading && provider === "rutracker" && (
        <p role="status">
          Первый поиск может занять до двух минут: RuTracker проверяет
          соединение.
        </p>
      )}
      {items?.length === 0 && <p>Ничего не найдено</p>}
      {virtual(items ?? [], (m, i) =>
        choose ? (
          <button key={i} className="result" onClick={() => choose(m)}>
            {m.artist} — {m.title}
            <small>
              {m.album} · {m.date}
            </small>
          </button>
        ) : provider === "rutracker" ? (
          <TopicCard key={m.url} topic={m as unknown as TopicRow} />
        ) : (
          <a
            className="result"
            key={i}
            href={m.url}
            target="_blank"
            rel="noreferrer"
          >
            {m.title} <ArrowUpRight size={16} />
            {(m.format || m.size || m.seeds != null || m.peers != null) && (
              <small>
                {[
                  m.format,
                  m.size,
                  m.seeds != null ? `Сиды: ${m.seeds}` : null,
                  m.peers != null ? `Личеры: ${m.peers}` : null,
                ]
                  .filter(Boolean)
                  .join(" · ")}
              </small>
            )}
          </a>
        ),
      )}
    </>
  );
}
