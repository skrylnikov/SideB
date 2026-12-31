import { Button, Checkbox, TextInput } from "@mantine/core";
import { useState } from "react";
import { time } from "./Cover";
import type { Track } from "./player";

type Field = "artist" | "title" | "album" | "date" | "genre";
type Row = {
  track_id: string;
  track_name: string;
  artist_name: string;
  artist_genres?: string;
  album_name?: string;
  release_year?: number;
  isrc?: string;
  duration: number;
  tempo?: number;
  energy?: number;
};
type Reply = {
  bridge: boolean;
  track: { truncated: boolean; candidates: Row[] };
};

export function Embeat({
  api,
  track,
  pick,
}: {
  api: (path: string, body: unknown) => Promise<Reply>;
  track?: Track;
  pick?: (field: Field, value: string) => void;
}) {
  const [artist, setArtist] = useState(track?.artist ?? "");
  const [title, setTitle] = useState(track?.title ?? "");
  const [code, setCode] = useState("");
  const [timed, setTimed] = useState(!!track?.duration);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState("");
  const [reply, setReply] = useState<Reply>();
  const id = code.trim();
  const seconds = timed && track ? Math.round(track.duration) : undefined;
  async function search() {
    const query = id
      ? /^[a-zA-Z0-9]{22}$/.test(id)
        ? { track_id: id }
        : { isrc: id.replaceAll("-", "").toUpperCase() }
      : { artist: artist.trim(), title: title.trim(), seconds };
    setBusy(true);
    setError("");
    setReply(undefined);
    try {
      setReply(await api("siftmesh/community/track", query));
    } catch (e) {
      setError((e as Error).message);
    } finally {
      setBusy(false);
    }
  }
  return (
    <section className="mesh-box" style={{ overflowWrap: "anywhere" }}>
      <h3>Embeat · SiftMesh</h3>
      <form
        onSubmit={(e) => {
          e.preventDefault();
          void search();
        }}
        onChange={() => {
          setReply(undefined);
          setError("");
        }}
      >
        <div className="mesh-actions">
          <TextInput
            label="Основной исполнитель"
            disabled={busy || !!id}
            value={artist}
            onChange={(e) => setArtist(e.currentTarget.value)}
          />
          <TextInput
            label="Название трека"
            disabled={busy || !!id}
            value={title}
            onChange={(e) => setTitle(e.currentTarget.value)}
          />
        </div>
        {track && track.duration > 0 && (
          <Checkbox
            mt="sm"
            label={`Учитывать длительность ${time(track.duration)} ± 3 с`}
            checked={timed && !id}
            disabled={busy || !!id}
            onChange={(e) => setTimed(e.currentTarget.checked)}
          />
        )}
        <TextInput
          mt="sm"
          label="Или ISRC / Spotify ID"
          disabled={busy}
          value={code}
          onChange={(e) => setCode(e.currentTarget.value)}
        />
        <p>
          В публичную сеть уйдёт{" "}
          {id
            ? "только идентификатор"
            : seconds
              ? "исполнитель, название и длительность"
              : "исполнитель и название"}
          .
        </p>
        <Button
          type="submit"
          loading={busy}
          disabled={!id && !(artist.trim() && title.trim())}
        >
          Найти в Embeat
        </Button>
      </form>
      {error && <p role="alert">{error}</p>}
      {reply && (
        <>
          <p role="status">
            {reply.bridge ? "Ответ бриджа" : "Копия на узле"} ·{" "}
            {reply.track.truncated
              ? "первые 20 совпадений"
              : `совпадений — ${reply.track.candidates.length}`}
          </p>
          {pick && (
            <p>
              Нажмите на нужное поле, чтобы перенести его в редактор. Проверьте
              изменения перед сохранением.
            </p>
          )}
          {reply.track.candidates.map((r, i) => {
            const fields: [Field, string, string | undefined][] = [
              ["title", "Название", r.track_name],
              ["artist", "Исполнитель", r.artist_name],
              ["album", "Альбом", r.album_name],
              ["date", "Год", r.release_year?.toString()],
              ["genre", "Жанры исполнителя", r.artist_genres],
            ];
            return (
              <article className="mesh-box" key={r.track_id + i}>
                <strong>
                  {r.artist_name} — {r.track_name}
                </strong>
                <div>
                  {[
                    r.album_name,
                    r.release_year,
                    time(r.duration),
                    r.tempo && r.tempo + " BPM",
                    r.energy != null &&
                      "Энергия " + Math.round(r.energy * 100) + "%",
                  ]
                    .filter(Boolean)
                    .join(" · ")}
                </div>
                <small>{r.artist_genres}</small>
                <div>
                  <small>
                    {r.isrc && r.isrc + " · "}
                    <a
                      href={"https://open.spotify.com/track/" + r.track_id}
                      target="_blank"
                      rel="noreferrer"
                    >
                      Spotify · {r.track_id}
                    </a>
                  </small>
                </div>
                {pick && (
                  <div className="mesh-actions">
                    {fields.map(
                      ([field, label, value]) =>
                        value &&
                        value !== track?.[field] && (
                          <Button
                            key={field}
                            size="compact-xs"
                            variant="light"
                            onClick={() => pick(field, value)}
                          >
                            {label}
                          </Button>
                        ),
                    )}
                  </div>
                )}
              </article>
            );
          })}
          <EmbeatCredit />
        </>
      )}
    </section>
  );
}

export function EmbeatCredit() {
  return (
    <p>
      <small>
        <a
          href="https://huggingface.co/datasets/GD-Studio/embeat_45m_spotify_tracks"
          target="_blank"
          rel="noreferrer"
        >
          Embeat · GD Studio
        </a>{" "}
        ·{" "}
        <a
          href="https://creativecommons.org/licenses/by-nc/4.0/"
          target="_blank"
          rel="noreferrer"
        >
          CC BY-NC 4.0
        </a>
        . Выборка полей для некоммерческих исследований. Источники — Anna’s
        Archive и Every Noise at Once.
      </small>
    </p>
  );
}
