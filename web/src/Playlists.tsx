import { virtual } from "./Virtual";
import { useEffect, useMemo, useState } from "react";
import { useStore } from "@nanostores/react";
import { Modal, TextInput, Button, Checkbox } from "@mantine/core";
import { Play, ArrowUp, ArrowDown, X, ListMusic } from "lucide-react";
import { albumKey, playable, taste, start, type Track } from "./player";
import { Cover } from "./Cover";
import {
  entry,
  unfinishedAlbums,
  lookup,
  matches,
  type Api,
  type List,
  type Rules,
} from "./collection";

function useLists(api: Api) {
  const [lists, set] = useState<List[]>([]);
  const [busy, wait] = useState(true);
  const [error, fail] = useState("");
  const [revision, reload] = useState(0);
  useEffect(() => {
    const c = new AbortController();
    wait(true);
    api("playlists", undefined, c.signal)
      .then(set)
      .catch((e) => {
        if (!c.signal.aborted) fail(e.message);
      })
      .finally(() => {
        if (!c.signal.aborted) wait(false);
      });
    return () => c.abort();
  }, [api, revision]);
  async function save(list: List, remove = false) {
    wait(true);
    fail("");
    try {
      const { id } = await api("playlists", { ...list, delete: remove });
      set((prev) =>
        remove
          ? prev.filter((p) => p.id !== id)
          : [
              {
                ...list,
                id,
                version: (list.version ?? 0) + 1,
                name: list.name.trim(),
              },
              ...prev.filter((p) => p.id !== id),
            ],
      );
      return id as number;
    } catch (e) {
      fail((e as Error).message);
      reload((n) => n + 1);
    } finally {
      wait(false);
    }
  }
  return { lists, busy, error, save };
}
const fields = [
  ["from", "Год от", 9999],
  ["to", "Год до", 9999],
  ["low", "Энергия от, %", 100],
  ["high", "Энергия до, %", 100],
  ["plays", "Прослушиваний от", 1000000],
  ["days", "Не слушал, дней", 36500],
] as const;
function Filters({
  rules,
  change,
}: {
  rules: Rules;
  change: (r: Rules) => void;
}) {
  return (
    <div className="list-filters">
      <TextInput
        label="Жанр"
        value={rules.genre}
        onChange={(e) => change({ ...rules, genre: e.target.value })}
      />
      <Checkbox
        label="Только любимые"
        checked={rules.liked}
        onChange={(e) => change({ ...rules, liked: e.target.checked })}
      />
      {fields.map(([key, label, max]) => (
        <TextInput
          key={key}
          type="number"
          label={label}
          min={0}
          max={max}
          value={rules[key] ?? ""}
          onChange={(e) =>
            change({
              ...rules,
              [key]: e.target.value === "" ? undefined : Number(e.target.value),
            })
          }
        />
      ))}
    </div>
  );
}
export function AddToList({
  tracks,
  api,
  close,
}: {
  tracks: Track[];
  api: Api;
  close: () => void;
}) {
  const { lists, save, busy, error } = useLists(api);
  const [name, set] = useState("");
  const items = tracks.map(entry);
  return (
    <Modal opened onClose={close} title="Сохранить в плейлист">
      <p>Треков для добавления · {items.length}</p>
      {error && <p role="alert">{error}</p>}
      <form
        className="personal-tools"
        onSubmit={async (e) => {
          e.preventDefault();
          if (await save({ name, content: { items } })) close();
        }}
      >
        <TextInput
          aria-label="Название плейлиста"
          placeholder="Название плейлиста"
          value={name}
          maxLength={100}
          onChange={(e) => set(e.target.value)}
        />
        <Button type="submit" disabled={!name.trim() || busy}>
          Создать
        </Button>
      </form>
      {virtual(
        lists.filter((l) => !l.content.rules),
        (l) => (
          <button
            key={l.id}
            className="personal-row"
            disabled={busy}
            onClick={async () => {
              if (
                await save({
                  ...l,
                  content: { items: [...l.content.items, ...items] },
                })
              )
                close();
            }}
          >
            <ListMusic size={18} />
            {l.name} · {l.content.items.length}
          </button>
        ),
      )}
    </Modal>
  );
}

export function Mosaic({ tracks }: { tracks: Track[] }) {
  const covers = new Map<string, Track>();
  for (const t of tracks) {
    covers.set(albumKey(t), t);
    if (covers.size === 4) break;
  }
  if (!covers.size) return null;
  const items = [...covers.values()];
  return (
    <div className="list-art">
      {(items.length === 4 ? items : items.slice(0, 1)).map((t) => (
        <Cover key={t.id} t={t} />
      ))}
    </div>
  );
}

export function Playlists({
  api,
  tracks,
  query,
  initial,
}: {
  api: Api;
  tracks: Track[];
  query: string;
  initial?: number;
}) {
  const { lists, save, busy, error } = useLists(api);
  const [selected, select] = useState<number | string>(initial ?? "recent");
  const [draft, edit] = useState<List | null>(null);
  const all = useStore(playable),
    profile = useStore(taste);
  const find = useMemo(() => lookup(all), [all]);
  const now = Date.now();
  const presets = useMemo(() => {
    const unfinished = unfinishedAlbums(tracks, profile, albumKey).flatMap(
      (a) => a.rest,
    );
    return [
      {
        key: "recent",
        name: "Недавно добавленные",
        tracks: tracks
          .filter((t) => t.added)
          .sort((a, b) => b.added! - a.added!)
          .slice(0, 100),
      },
      {
        key: "liked",
        name: "Забытые любимые",
        tracks: tracks.filter((t) =>
          matches(t, { genre: "", liked: true, days: 30 }, profile, Date.now()),
        ),
      },
      { key: "unfinished", name: "Недослушанные альбомы", tracks: unfinished },
    ];
  }, [tracks, profile]);
  const list = lists.find((l) => l.id === selected);
  const preset = presets.find((p) => p.key === selected);
  const rules = list?.content.rules;
  const items = preset
    ? preset.tracks.map(entry)
    : rules
      ? tracks.filter((t) => matches(t, rules, profile, now)).map(entry)
      : (list?.content.items ?? []);
  const filter = query.trim().toLowerCase();
  const songs: Track[] = [];
  const rows = items
    .map((item, i) => ({ item, i, t: find(item) }))
    .filter(({ item, t }) => {
      const v = t || item;
      return [v.title, v.artist, v.album]
        .join(" ")
        .toLowerCase()
        .includes(filter);
    })
    .map((row) => {
      const at = songs.length;
      if (row.t) songs.push(row.t);
      return { ...row, at };
    });
  function rearrange(i: number, to?: number) {
    if (!list || rules) return;
    const updated = items.slice();
    const [item] = updated.splice(i, 1);
    if (to != null) updated.splice(to, 0, item);
    void save({ ...list, content: { items: updated } });
  }
  function create(smart: boolean) {
    edit({
      name: "",
      content: { items: [], rules: smart ? { genre: "", liked: false } : null },
    });
  }

  return (
    <section className="personal">
      <div className="personal-tools">
        <h1 className="page-title">Плейлисты</h1>
        <Button onClick={() => create(false)}>Новый плейлист</Button>
        <Button variant="light" onClick={() => create(true)}>
          Умный плейлист
        </Button>
      </div>
      {error && <p role="alert">{error}</p>}
      <div className="personal-tools choices">
        {presets.map((p) => (
          <button
            key={p.key}
            aria-pressed={selected === p.key}
            onClick={() => select(p.key)}
          >
            {p.name}
          </button>
        ))}
        {virtual(lists, (l) => (
          <button
            key={l.id}
            aria-pressed={selected === l.id}
            onClick={() => select(l.id!)}
          >
            {l.name}
            {l.content.rules ? " · авто" : ""}
          </button>
        ))}
      </div>
      <div className="personal-tools">
        <Mosaic tracks={songs} />
        <h2>{list?.name || preset?.name}</h2>
        <button disabled={!songs.length} onClick={() => start(songs)}>
          <Play size={16} />
          Слушать · {songs.length}
        </button>
        {list && (
          <>
            <button disabled={busy} onClick={() => edit(list)}>
              Изменить плейлист
            </button>
            <button
              disabled={busy}
              onClick={async () => {
                if (
                  confirm(
                    "Удалить плейлист «" +
                      list.name +
                      "»? Треки останутся в библиотеке.",
                  ) &&
                  (await save(list, true))
                )
                  select("recent");
              }}
            >
              Удалить плейлист
            </button>
          </>
        )}
      </div>
      {selected === "recent" && (
        <p>
          Последние 100 добавлений с момента включения учёта. У старых файлов
          дата добавления неизвестна.
        </p>
      )}
      {selected === "liked" && (
        <p>
          Любимые треки с известной датой последнего прослушивания, которые не
          звучали 30 дней.
        </p>
      )}
      {selected === "unfinished" && (
        <p>Ещё не звучавшие треки из альбомов, которые вы начали слушать.</p>
      )}
      {!rows.length && !busy && (
        <p>
          {filter
            ? "Нет совпадений"
            : "Здесь пока нет треков. Добавляйте их через меню «+» или сохраняйте очередь."}
        </p>
      )}
      {virtual(rows, ({ t, item, i, at }) => {
        return (
          <div key={i} className="personal-row">
            <button
              className="song-link"
              disabled={!t}
              onClick={() => start(songs, at)}
            >
              <Cover t={t} />
              <b>{(t || item).title}</b>
              <small>
                {(t || item).artist}
                {!t ? " · Недоступно" : ""}
              </small>
            </button>
            {list && !rules && (
              <>
                <button
                  disabled={busy || !!filter || i === 0}
                  aria-label="Поднять"
                  onClick={() => rearrange(i, i - 1)}
                >
                  <ArrowUp size={18} />
                </button>
                <button
                  disabled={busy || !!filter || i === items.length - 1}
                  aria-label="Опустить"
                  onClick={() => rearrange(i, i + 1)}
                >
                  <ArrowDown size={18} />
                </button>
                <button
                  disabled={busy}
                  aria-label="Убрать из плейлиста"
                  onClick={() => rearrange(i)}
                >
                  <X size={18} />
                </button>
              </>
            )}
          </div>
        );
      })}
      <Modal
        opened={!!draft}
        onClose={() => edit(null)}
        title={draft?.content.rules ? "Умный плейлист" : "Плейлист"}
      >
        {draft && (
          <form
            onSubmit={async (e) => {
              e.preventDefault();
              const id = await save(draft);
              if (id) {
                select(id);
                edit(null);
              }
            }}
          >
            <TextInput
              label="Название плейлиста"
              maxLength={100}
              value={draft.name}
              onChange={(e) => edit({ ...draft, name: e.target.value })}
            />
            {draft.content.rules && (
              <Filters
                rules={draft.content.rules}
                change={(rules) =>
                  edit({ ...draft, content: { items: [], rules } })
                }
              />
            )}
            {error && <p role="alert">{error}</p>}
            <Button mt="md" type="submit" disabled={busy || !draft.name.trim()}>
              Сохранить
            </Button>
          </form>
        )}
      </Modal>
    </section>
  );
}
