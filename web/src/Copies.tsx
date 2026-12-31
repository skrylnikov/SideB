import { useEffect, useState } from "react";
import { useStore } from "@nanostores/react";
import { Button, Tabs, TextInput } from "@mantine/core";
import { Search, ChevronDown, Check, HardDrive, Download } from "lucide-react";
import { SiftMesh } from "./screens";
import { Cover, time } from "./Cover";
import type { Api } from "./collection";
import { library, type Track } from "./player";
import { formatBytes } from "./Volunteer";

type Source = {
  id: string;
  download: boolean;
  number: number;
  date: string;
  format: string;
  release: string;
  tracks: Pick<Track, "id" | "track" | "title" | "duration">[];
};
type Group = {
  id: string;
  album: string;
  artist: string;
  exact: boolean;
  compatible: boolean;
  compact: boolean;
  merged: boolean;
  matches: number;
  preferred?: string;
  sources: Source[];
};
type Props = { api: Api; refresh: () => Promise<void> };

export function Copies(props: Props) {
  const [query, search] = useState("");
  return (
    <Tabs defaultValue="albums" keepMounted={false}>
      <Tabs.List mb="md">
        <Tabs.Tab value="albums">Альбомы</Tabs.Tab>
        <Tabs.Tab value="tracks">Треки</Tabs.Tab>
      </Tabs.List>
      <Tabs.Panel value="albums">
        <AlbumCopies {...props} />
      </Tabs.Panel>
      <Tabs.Panel value="tracks">
        <TextInput
          leftSection={<Search size={16} />}
          value={query}
          onChange={(e) => search(e.currentTarget.value)}
          placeholder="Исполнитель, альбом или трек"
          aria-label="Поиск повторных треков"
        />
        <SiftMesh {...props} duplicates filter={query} />
      </Tabs.Panel>
    </Tabs>
  );
}

function AlbumCopies({ api, refresh }: Props) {
  const tracks = useStore(library);
  const [query, search] = useState("");
  const [groups, set] = useState<Group[]>(),
    [filter, show] = useState("Все"),
    [busy, wait] = useState(false),
    [error, fail] = useState(""),
    [notice, notify] = useState(""),
    [tick, reload] = useState(0);
  useEffect(() => {
    const controller = new AbortController();
    api("copies", undefined, controller.signal)
      .then((result) => {
        if (!controller.signal.aborted) set(result);
      })
      .catch((e) => {
        if (!controller.signal.aborted) fail(e.message);
      });
    return () => controller.abort();
  }, [api, tick, tracks]);
  const byId = new Map(tracks.map((t) => [t.id, t]));
  const status = (g: Group) =>
    g.merged ? "Объединены" : g.exact ? "Разделены" : "На проверку";
  const list = (groups ?? [])
    .filter((g) =>
      (g.artist + " " + g.album)
        .toLowerCase()
        .includes(query.trim().toLowerCase()),
    )
    .sort(
      (a, b) =>
        a.artist.localeCompare(b.artist, "ru") ||
        a.album.localeCompare(b.album, "ru"),
    );
  const visible = list.filter((g) => filter === "Все" || status(g) === filter);
  async function action(g: Group, preferred?: string, compact = false) {
    if (
      compact &&
      !window.confirm(
        "Заменить побайтово одинаковые файлы в загрузках жёсткими ссылками? Оба пути останутся доступны, но изменение содержимого одного файла затронет и второй. Исходная медиатека не изменится.",
      )
    )
      return;
    if (
      !compact &&
      preferred &&
      !g.exact &&
      !window.confirm(
        "Звук или формат различаются. Показывать выбранную версию и использовать остальные как резервные? Объединение можно отменить.",
      )
    )
      return;
    wait(true);
    fail("");
    notify("");
    try {
      if (compact) {
        const { bytes } = await api("copies/compact", {
          cluster: g.id,
          confirmed: true,
        });
        notify(
          bytes
            ? "Объём объединённых файлов · " + formatBytes(bytes)
            : "Нет отдельных побайтово одинаковых файлов, доступных для объединения.",
        );
      } else {
        await api("copies", { cluster: g.id, preferred, split: !preferred });
        notify(
          preferred ? "Основная копия выбрана." : "Копии показаны отдельно.",
        );
      }
      await refresh();
      reload((n) => n + 1);
    } catch (e) {
      fail((e as Error).message);
    } finally {
      wait(false);
    }
  }
  return (
    <section className="copies personal">
      <div className="personal-tools">
        <TextInput
          flex="1"
          leftSection={<Search size={16} />}
          value={query}
          onChange={(e) => search(e.currentTarget.value)}
          placeholder="Исполнитель или альбом"
          aria-label="Поиск дублей"
        />
        <Button
          variant="light"
          disabled={busy}
          onClick={() => {
            fail("");
            reload((n) => n + 1);
          }}
        >
          Обновить список
        </Button>
      </div>
      <p>
        Совпадающие записи занимают одну строку в альбоме. Если основная копия
        недоступна, плеер откроет резервную.
      </p>
      <div className="personal-tools choices">
        {["Все", "На проверку", "Объединены", "Разделены"].map((f) => (
          <button key={f} onClick={() => show(f)} aria-pressed={filter === f}>
            {f} ·{" "}
            {f === "Все"
              ? list.length
              : list.filter((g) => status(g) === f).length}
          </button>
        ))}
      </div>
      {error && <p role="alert">{error}</p>}
      {notice && <p role="status">{notice}</p>}
      {!error && !visible.length && (
        <p role="status">
          {groups ? "В этой выборке дублей нет." : "Проверяем каталог…"}
        </p>
      )}
      {visible.map((g) => {
        const cover = g.sources.map((s) => byId.get(s.id)).find(Boolean);
        const downloads = g.sources.filter((s) => s.download).length;
        return (
          <details key={g.id} className="copy-group">
            <summary>
              <Cover t={cover} />
              <span>
                <b>{g.album}</b>
                <small>
                  {g.artist} · Источников {g.sources.length}
                </small>
              </span>
              <span className="copy-status" data-merged={g.merged}>
                {g.merged && <Check size={15} />}
                {status(g)}
              </span>
              <ChevronDown size={18} />
            </summary>
            <p>
              {g.exact
                ? "У повторяющихся дорожек совпадают позиции и контрольные суммы звука или файлов."
                : g.compatible
                  ? "Сверьте форматы и длительность дорожек. Полное совпадение звука не подтверждено."
                  : "Есть различия в составе, данных издания или записях. Версии показаны отдельно."}
            </p>
            {!g.exact && g.matches > 0 && (
              <p>Совпадений по данным SiftMesh · {g.matches}</p>
            )}
            <div className="copy-sources">
              {g.sources.map((s) => (
                <article key={s.id}>
                  <strong>
                    {s.download ? (
                      <Download size={16} />
                    ) : (
                      <HardDrive size={16} />
                    )}
                    {s.download ? "Загрузка" : "Медиатека"} · {s.number}
                  </strong>
                  <small>
                    {[s.format?.toUpperCase(), s.date, s.tracks.length + " тр."]
                      .filter(Boolean)
                      .join(" · ")}
                  </small>
                  {s.release && <small>Издание · {s.release}</small>}
                  {s.id === g.preferred ? (
                    <b className="copy-chosen">
                      <Check size={16} />
                      Основная копия
                    </b>
                  ) : (
                    g.compatible && (
                      <Button
                        disabled={busy}
                        size="compact-sm"
                        variant="light"
                        onClick={() => action(g, s.id)}
                      >
                        {g.merged
                          ? "Сделать основной"
                          : "Объединить с этой копией"}
                      </Button>
                    )
                  )}
                  {s.tracks.map((t) => (
                    <div key={t.id} className="copy-track">
                      <span>{t.track}</span>
                      {t.title}
                      <time>{time(t.duration)}</time>
                    </div>
                  ))}
                </article>
              ))}
            </div>
            <div className="personal-tools">
              {g.merged && (
                <Button
                  disabled={busy}
                  variant="light"
                  onClick={() => action(g)}
                >
                  Показать отдельно
                </Button>
              )}
              {g.compact && g.merged && g.exact && downloads > 1 && (
                <Button
                  disabled={busy}
                  variant="subtle"
                  onClick={() => action(g, undefined, true)}
                >
                  Сэкономить место в загрузках
                </Button>
              )}
            </div>
          </details>
        );
      })}
    </section>
  );
}
