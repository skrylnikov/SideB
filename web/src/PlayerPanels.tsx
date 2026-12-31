import { Drawer, FileButton, Button } from "@mantine/core";
import { useStore } from "@nanostores/react";
import { useEffect, useMemo, useRef, useState } from "react";
import { ListMusic, Mic2, ArrowUpRight } from "lucide-react";
import { Cover, time } from "./Cover";
import {
  index,
  move,
  playableById,
  position,
  queue,
  seek,
  type Track,
} from "./player";
import { parseLyrics } from "./lyrics";

function Upcoming({ open }: { open: () => void }) {
  const byId = useStore(playableById),
    ids = useStore(queue),
    current = useStore(index);
  return (
    <>
      <button className="manage-queue" onClick={open}>
        Управлять очередью <ArrowUpRight size={17} />
      </button>
      {ids.slice(current, current + 31).map((id, step) => {
        const track = byId.get(id);
        if (!track) return null;
        return (
          <button
            key={current + step}
            className="upcoming-song"
            aria-current={!step ? "true" : undefined}
            disabled={!step}
            onClick={() => move(step)}
          >
            <Cover t={track} />
            <span>
              <b>{track.title}</b>
              <small>{track.artist}</small>
            </span>
            <small>{time(track.duration)}</small>
          </button>
        );
      })}
      {current === ids.length - 1 && <p>Это последний трек в очереди.</p>}
      {ids.length > current + 31 && <p>Показаны ближайшие 30 треков.</p>}
    </>
  );
}

function Lyrics({ duration, visible }: { duration: number; visible: boolean }) {
  const [lines, set] = useState<ReturnType<typeof parseLyrics>>([]);
  const [error, fail] = useState("");
  const at = useStore(position);
  let active = visible ? lines.length - 1 : -1;
  while (active >= 0 && lines[active].at > at) active--;
  const current = useRef<HTMLButtonElement>(null);
  useEffect(() => {
    if (visible) current.current?.scrollIntoView({ block: "center" });
  }, [active, lines, visible]);
  const lyrics = useMemo(
    () => (
      <div className="lyric-lines">
        {lines.map(
          ({ at, words }, i) =>
            words && (
              <button
                key={i}
                aria-current={i === active ? "true" : undefined}
                ref={i === active ? current : null}
                onClick={() => seek(Math.min(Math.max(0, at), duration))}
              >
                {words}
              </button>
            ),
        )}
      </div>
    ),
    [lines, active, duration],
  );
  async function load(file: File | null) {
    if (!file) return;
    if (file.size > 512 * 1024) return fail("Выберите файл до 512 КБ.");
    try {
      const parsed = parseLyrics(await file.text());
      if (!parsed.some((line) => line.words))
        return fail("Не нашлось строк с отметками времени.");
      set(parsed);
      fail("");
    } catch {
      fail("Не удалось прочитать файл.");
    }
  }
  return (
    <>
      {!lines.length && (
        <p>
          Откройте файл LRC для этого трека. Текст останется в браузере до смены
          трека или закрытия плеера.
        </p>
      )}
      <FileButton onChange={load} accept=".lrc">
        {(props) => (
          <Button variant="default" {...props}>
            {lines.length ? "Заменить LRC" : "Открыть LRC"}
          </Button>
        )}
      </FileButton>
      {error && <p role="alert">{error}</p>}
      {visible && lyrics}
    </>
  );
}

export type PlayerPanel = "Очередь" | "Текст песни";
export function PlayerPanels({
  track,
  open,
  panel,
  show,
}: {
  track: Track;
  open: () => void;
  panel: PlayerPanel | null;
  show: (next: PlayerPanel | null) => void;
}) {
  return (
    <>
      <div>
        <button
          aria-label="Текст песни"
          title="Текст песни"
          onClick={() => show("Текст песни")}
        >
          <Mic2 size={21} />
        </button>
        <button
          aria-label="Открыть очередь"
          title="Очередь"
          onClick={() => show("Очередь")}
        >
          <ListMusic />
        </button>
      </div>
      <Drawer
        position="right"
        opened={!!panel}
        onClose={() => show(null)}
        title={panel}
        size={410}
        closeButtonProps={{ "aria-label": "Закрыть панель" }}
        keepMounted
      >
        <div hidden={panel !== "Текст песни"}>
          <Lyrics
            key={track.id}
            duration={track.duration}
            visible={panel === "Текст песни"}
          />
        </div>
        {panel === "Очередь" && <Upcoming open={open} />}
      </Drawer>
    </>
  );
}
