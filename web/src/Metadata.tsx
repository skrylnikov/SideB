import { type Track } from "./player";
import { useState, useEffect } from "react";
import { performers } from "./discography";
import { run, api, refresh } from "./api";
import { Textarea, Button, TextInput, Checkbox } from "@mantine/core";
import { Embeat } from "./Embeat";
import { Lookup } from "./ReleaseLookup";

function ArtistRule({ track, close }: { track: Track; close: () => void }) {
  const [value, set] = useState(
    performers(track)
      .map((c) => c.name)
      .join("\n"),
  );
  const names = value
    .split("\n")
    .map((n) => n.trim())
    .filter(Boolean);
  function apply(names: string[]) {
    run(async () => {
      await api("artist-rule", { label: track.artist, names });
      await refresh();
      close();
    });
  }
  return (
    <details style={{ marginTop: 16 }}>
      <summary>
        Исполнители ·{" "}
        {performers(track)
          .map((c) => c.name)
          .join(" · ")}
      </summary>
      <p>
        Правило для всех треков с записью «{track.artist}», включая будущие.
        Теги файлов сохранятся.
      </p>
      <Textarea
        autosize
        minRows={2}
        label="По одному имени на строку"
        value={value}
        onChange={(e) => set(e.currentTarget.value)}
      />
      <Button mt="sm" disabled={names.length < 2} onClick={() => apply(names)}>
        Разделить исполнителей
      </Button>
      <Button variant="subtle" onClick={() => apply([track.artist])}>
        Считать одним исполнителем
      </Button>
      {track.artistSource === "manual" && (
        <Button variant="subtle" onClick={() => apply([])}>
          Вернуть авторазбор
        </Button>
      )}
    </details>
  );
}

const editable = [
  "title",
  "artist",
  "album",
  "albumArtist",
  "date",
  "genre",
] as const;

type Field = (typeof editable)[number];

type Origin = {
  source: string;
  locked: boolean;
  automatic: string | null;
  automaticSource: string;
  release?: string;
};

type Revision = {
  fields: Track;
  source: string;
  created?: number;
  provenance: Record<Field, Origin>;
};

function originName(source: string, release?: string) {
  if (source === "auto")
    return sourceNames[sourceOf(release || "")] + " · авто";
  return (
    (
      {
        manual: "Вручную",
        file: "Теги файла",
        filename: "Имя файла",
        folder: "Название папки",
        siftmesh: "SiftMesh",
        embeat: "Embeat",
        legacy: "Старая правка · источник неизвестен",
      } as Record<string, string>
    )[source] ||
    sourceNames[source] ||
    source
  );
}

export function Edit({ track, close }: { track: Track; close: () => void }) {
  const [versions, history] = useState<Revision[]>([]);
  useEffect(() => {
    run(async () => history(await api("tracks/" + track.id)));
  }, [track.id]);
  const [t, set] = useState(track);
  const [actions, change] = useState<
    Partial<Record<Field, "manual" | "auto" | "embeat">>
  >({});
  const [proposal, chooseProposal] = useState<Partial<Track>>();
  const origins = versions[0]?.provenance;
  function edit(k: Field, value: string, mode: "manual" | "auto" | "embeat") {
    change({ ...actions, [k]: mode });
    set({ ...t, [k]: value });
  }
  return (
    <>
      <h3>Данные трека</h3>
      {t.embeat && (
        <small>
          {[
            "Embeat",
            t.embeat.isrc,
            t.embeat.tempo && t.embeat.tempo + " BPM",
            t.embeat.energy != null &&
              "Энергия " + Math.round(t.embeat.energy * 100) + "%",
          ]
            .filter(Boolean)
            .join(" · ")}
        </small>
      )}
      {editable.map((k, i) => {
        const label = [
          "Название",
          "Исполнитель",
          "Альбом",
          "Исполнитель альбома",
          "Дата издания",
          "Жанр",
        ][i];
        const origin = origins?.[k];
        const locked = actions[k] ? actions[k] !== "auto" : origin?.locked;
        const candidate =
          (proposal
            ? (proposal[k] ?? versions.at(-1)?.fields[k])
            : origin?.automatic) ?? "";
        const from =
          proposal?.[k] != null
            ? "MusicBrainz"
            : proposal
              ? originName(versions.at(-1)?.provenance[k].source ?? "file")
              : origin && originName(origin.automaticSource, origin.release);
        const changes = versions.filter(
          (v, j) =>
            j === versions.length - 1 ||
            v.fields[k] !== versions[j + 1].fields[k] ||
            v.provenance[k].source !== versions[j + 1].provenance[k].source,
        );
        return (
          <div key={k} className="metadata-field">
            <TextInput
              label={label}
              value={t[k] ?? ""}
              onChange={(e) => edit(k, e.target.value, "manual")}
            />
            {origin && (
              <div className="metadata-source">
                <span>
                  {locked
                    ? (actions[k]
                        ? originName(actions[k])
                        : originName(origin.source, origin.release)) +
                      " · закреплено"
                    : from}
                </span>
                <Button
                  size="compact-xs"
                  variant="subtle"
                  disabled={
                    k === "title" && !(locked ? candidate : t[k])?.trim()
                  }
                  onClick={() =>
                    locked
                      ? edit(k, candidate, "auto")
                      : edit(k, t[k] ?? "", "manual")
                  }
                >
                  {locked ? "Вернуть авто" : "Закрепить"}
                </Button>
              </div>
            )}
            {locked && candidate !== t[k] && (
              <small>
                {from} · {candidate || "пусто"}
              </small>
            )}
            {changes.length > 1 && (
              <details>
                <summary>История поля «{label}»</summary>
                {changes.map((v, j) => (
                  <div key={j}>
                    {v.fields[k] || "Пусто"} ·{" "}
                    {originName(
                      v.provenance[k].source,
                      v.provenance[k].release,
                    )}{" "}
                    {v.created &&
                      " · " + new Date(v.created * 1000).toLocaleString("ru")}
                  </div>
                ))}
              </details>
            )}
          </div>
        );
      })}
      <Button
        mt="md"
        disabled={!t.title.trim() || !origins}
        onClick={() =>
          run(async () => {
            await api("tracks/" + track.id, {
              ...t,
              revision: track.revision,
              provider: proposal ? "musicbrainz" : "manual",
              proposal,
              manualFields: editable.filter((k) => actions[k] === "manual"),
              embeatFields: editable.filter((k) => actions[k] === "embeat"),
              autoFields: editable.filter((k) => actions[k] === "auto"),
            });
            await refresh();
            close();
          })
        }
      >
        Сохранить
      </Button>
      {track.artist && t.artist === track.artist && (
        <ArtistRule track={track} close={close} />
      )}
      {versions.length > 1 && (
        <details style={{ marginTop: 16 }}>
          <summary>История изменений</summary>
          {versions.map((v, i) => (
            <button
              key={i}
              className="result"
              onClick={() => {
                const fields = Object.fromEntries(
                  editable.map((k) => [k, v.fields[k] ?? ""]),
                );
                set({ ...track, ...fields });
                chooseProposal(undefined);
                change(
                  Object.fromEntries(
                    editable
                      .filter((k) => fields[k] !== (track[k] ?? ""))
                      .map((k) => [k, "manual"]),
                  ),
                );
              }}
            >
              {v.fields.artist} — {v.fields.title}
              <small>
                {v.source === "embeat"
                  ? "Embeat · автоматически"
                  : v.source === "file"
                    ? v.fields.pathSources
                      ? "Теги и путь файла"
                      : "Теги файла"
                    : (v.source === "manual"
                        ? "Вручную"
                        : v.source === "auto"
                          ? sourceNames[sourceOf(v.fields.release)] +
                            " · автоматически"
                          : v.source === "siftmesh"
                            ? "SiftMesh"
                            : sourceNames[v.source] || "MusicBrainz") +
                      " · " +
                      new Date(v.created! * 1000).toLocaleString("ru")}
              </small>
            </button>
          ))}
          <p>Выберите версию и нажмите «Сохранить».</p>
        </details>
      )}
      <Embeat
        api={api}
        track={t}
        pick={(field, value) => edit(field, value, "embeat")}
      />
      <h3>MusicBrainz</h3>
      <Lookup
        provider="musicbrainz"
        initial={track.artist + " " + track.title}
        choose={(m) => {
          const next: Partial<Track> = {
            artistIds: "",
            albumArtistIds: "",
            releaseGroup: "",
            albumArtist: "",
            title: m.title,
            artist: m.artist,
            credits: m.credits,
            album: m.album,
            date: m.date,
            recording: m.recording,
            release: m.release,
          };
          chooseProposal(next);
          const preview = { ...t };
          for (const k of editable) {
            if (actions[k] ? actions[k] !== "auto" : origins?.[k].locked)
              continue;
            preview[k] = next[k] ?? versions.at(-1)?.fields[k] ?? "";
          }
          set(preview);
        }}
      />
      {proposal && <p>Издание выбрано. Проверьте данные и сохраните.</p>}
    </>
  );
}

export const sourceNames: Record<string, string> = {
  musicbrainz: "MusicBrainz",
  deezer: "Deezer",
  itunes: "iTunes",
  lastfm: "Last.fm",
};

export function sourceOf(id = "") {
  const prefix = id.split(":")[0];
  return Object.hasOwn(sourceNames, prefix) ? prefix : "musicbrainz";
}

export type CatalogStatus = {
  embeat?: boolean;
  enabled: boolean;
  sources: string[];
  paused: string[];
};

export function albumState(list: Track[]) {
  if (list.every((t) => t.source === "auto" || !!t.originalAlbum))
    return sourceNames[sourceOf(list[0].release)] + " · авто";
  if (list.every((t) => t.release))
    return sourceNames[sourceOf(list[0].release)];
  if (list.some((t) => t.release)) return "Привязана часть треков";
  if (
    !list[0].check &&
    list.some(
      (t) =>
        t.pathSources?.artist || t.pathSources?.album || t.pathSources?.title,
    )
  )
    return "Нужна проверка";
  if (list.some((t) => t.revision) && !list.some((t) => t.check))
    return "Есть правки";
  if (!list[0].album || !(list[0].albumArtist || list[0].artist))
    return "Мало данных";
  if (list[0].check === "retry") return "Ждём повторного поиска";
  if (list[0].check === "review_retry") return "Нужна проверка";
  if (list[0].check === "missing") return "Не найдено";
  if (list[0].check === "review" || list.length === 1) return "Нужна проверка";
  return "Без привязки";
}

export const checkReasons: Record<string, string> = {
  missing: "Издание не найдено",
  ambiguous: "Не удалось выбрать одно издание",
  mismatch: "Отличаются название, исполнитель или число треков",
  tracks: "Не прошла сверка треклиста и тегов",
  single: "Один трек — нужно ручное подтверждение",
  long: "Слишком длинный запрос",
  paused: "Источник на паузе",
  error: "Ошибка поиска",
};

export function pathSummary(files: Track[]) {
  const fields: Record<string, string> = {
    artist: "исполнитель",
    album: "альбом",
    date: "дата",
    title: "название трека",
    track: "номер трека",
  };
  return (["folder", "filename"] as const).map((source) => {
    const names = Object.keys(fields)
      .filter((key) => files.some((t) => t.pathSources?.[key] === source))
      .map((key) => fields[key]);
    return names.length ? (
      <small key={source}>
        {source === "folder" ? "Из папки" : "Из имени файла"} ·{" "}
        {names.join(", ")}
      </small>
    ) : null;
  });
}

export function reviewDetails(files: Track[]) {
  return (
    files.find((t) => !t.release && t.checkDetails?.length)?.checkDetails ?? []
  );
}

export function CatalogPreferences() {
  const [state, show] = useState<CatalogStatus>();
  const [busy, working] = useState(false);
  useEffect(() => {
    let alive = true;
    const load = () =>
      run(async () => {
        const r = await api("enrichment");
        if (alive) show(r);
      });
    load();
    const id = setInterval(load, 10000);
    return () => {
      alive = false;
      clearInterval(id);
    };
  }, []);
  return (
    <div className="catalog-preferences">
      <Checkbox
        label="Автоподбор метаданных"
        checked={!!state?.enabled}
        disabled={!state || busy}
        onChange={() =>
          run(async () => {
            working(true);
            try {
              await api("enrichment", { enabled: !state?.enabled });
              show(await api("enrichment"));
            } finally {
              working(false);
            }
          })
        }
      />
      <small>
        {state && (
          <>
            {state.embeat && (
              <>
                Embeat заполняет пропуски в жанре, годе и альбоме при
                однозначном совпадении трека.{" "}
              </>
            )}
            Поиск по исполнителю и альбому ·{" "}
            {state.sources.map((n) => sourceNames[n]).join(", ")}. Для карточек
            отправляем имена в Wikidata, запрашиваем биографии в Википедии, топ
            и даты релизов в Deezer, фото по ID в Яндекс Музыке. Если включена
            публикация альбомов, фотографии тоже могут попасть в раздачи.
            {state.enabled && state.paused.length > 0 && (
              <>
                {" "}
                На паузе · {state.paused.map((n) => sourceNames[n]).join(", ")}.
                Повтор через 5 минут.
              </>
            )}
            {!state.sources.includes("lastfm") && <> Для Last.fm нужен ключ.</>}
          </>
        )}
      </small>
    </div>
  );
}
