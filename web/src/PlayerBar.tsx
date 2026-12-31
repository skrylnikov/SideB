import { useStore } from "@nanostores/react";
import {
  playableById,
  type Track,
  queue,
  index,
  volume,
  playing,
  position,
  taste,
  wave,
  move,
  toggle,
  seek,
  mute,
  like,
} from "./player";
import { useRef, useEffect, useState } from "react";
import type { DetailPage } from "./LibraryDetails";
import { Details } from "./screens";
import { type PlayerPanel, PlayerPanels } from "./PlayerPanels";
import {
  SkipBack,
  Pause,
  Play,
  SkipForward,
  Volume2,
  VolumeX,
  ListMusic,
  ChevronDown,
  Heart,
  Radio,
} from "lucide-react";
import { time, Cover } from "./Cover";
import { prepareScratch } from "./stylus";
import { performers } from "./discography";
import { SaveTrack, Favorite } from "./TrackActions";
import { api } from "./api";
import { RadioButton, preview } from "./RadioPreview";
import { Modal } from "@mantine/core";
import { Vinyl } from "./Turntable";
import { identity } from "./wave";
import { SleepMenu } from "./QueueControls";

function Timeline({ t }: { t: Track | undefined }) {
  const at = useStore(position);
  return (
    <div className="timeline">
      {time(at)}
      <input
        aria-label="Перемотка"
        onPointerDown={prepareScratch}
        type="range"
        min="0"
        max={t?.duration || 1}
        step=".1"
        value={at}
        style={
          {
            "--fill": (100 * at) / (t?.duration || 1) + "%",
          } as React.CSSProperties
        }
        disabled={!t}
        onChange={(e) => seek(+e.target.value)}
      />
      {time(t?.duration || 0)}
    </div>
  );
}

export function Player({ open }: { open: () => void }) {
  const byId = useStore(playableById),
    q = useStore(queue),
    i = useStore(index),
    level = useStore(volume),
    on = useStore(playing);
  const previous = useRef(i);
  const direction = useRef("next");
  useEffect(() => {
    if (i !== previous.current)
      direction.current = i < previous.current ? "prev" : "next";
    previous.current = i;
  }, [i]);
  const change =
    i === previous.current
      ? direction.current
      : i < previous.current
        ? "prev"
        : "next";
  const [picked, setPicked] = useState<DetailPage | null>(null);
  function pick(next: DetailPage | null) {
    if (next) {
      window.dispatchEvent(new Event("sideb-navigate"));
      showScreen("closed");
    }
    setPicked(next);
  }
  const t = byId.get(q[i]);
  const [screen, showScreen] = useState<"closed" | "player" | PlayerPanel>(
    "closed",
  );
  const full = screen !== "closed" && !!t;
  const panel = screen === "closed" || screen === "player" ? null : screen;
  const liked = useStore(taste);
  const mode = useStore(wave);
  const swipe = useRef<{ x: number; y: number; id: number } | null>(null);
  const controls = (
    <>
      <div className="controls">
        <button aria-label="Назад" disabled={i <= 0} onClick={() => move(-1)}>
          <SkipBack />
        </button>
        <button
          className="play"
          aria-label={on ? "Пауза" : "Играть"}
          disabled={!byId.size}
          onClick={toggle}
        >
          {on ? <Pause key="pause" /> : <Play key="play" />}
        </button>
        <button
          aria-label="Далее"
          disabled={i >= q.length - 1}
          onClick={() => move(1)}
        >
          <SkipForward />
        </button>
      </div>
      <Timeline t={t} />
      <div className="volume">
        <button
          aria-label={level ? "Выключить звук" : "Включить звук"}
          onClick={mute}
        >
          {level ? <Volume2 size={20} /> : <VolumeX size={20} />}
        </button>
        <input
          aria-label="Громкость"
          type="range"
          min="0"
          max="100"
          value={level}
          style={{ "--fill": level + "%" } as React.CSSProperties}
          title={level + "%"}
          aria-valuetext={level + "%"}
          onChange={(e) => volume.set(+e.target.value)}
        />
      </div>
    </>
  );
  return (
    <footer>
      <div className={"flex track-change " + change} key={t?.id}>
        <button
          className="open-player"
          disabled={!t}
          aria-label="Развернуть плеер"
          onClick={() => showScreen("player")}
        >
          <Cover key={t?.id} t={t} />
        </button>
        <div>
          <button
            className="open-title"
            disabled={!t}
            onClick={() => showScreen("player")}
          >
            <b>{t?.title || "Нет трека"}</b>
          </button>
          <small>
            {t?.origin ? (
              <>
                <button
                  className="now-credit"
                  onClick={() =>
                    pick({ artist: performers(t)[0].key, list: [t] })
                  }
                >
                  {t.artist}
                </button>{" "}
                · {t.origin} <SaveTrack key={t.id} track={t} api={api} />
              </>
            ) : t?.artist ? (
              performers(t).map((c, i) => (
                <span key={c.key}>
                  {i > 0 ? (c.role === "featured" ? " feat. " : ", ") : ""}
                  <button
                    style={{
                      display: "inline",
                      padding: 0,
                      font: "inherit",
                      color: "inherit",
                    }}
                    onClick={() => pick({ artist: c.key, list: [t] })}
                  >
                    {c.name}
                  </button>
                </span>
              ))
            ) : (
              "SideB"
            )}
          </small>
        </div>
      </div>
      {t && !full && <Favorite track={t} />}
      {!full && controls}
      {t && <RadioButton track={t} />}
      <button aria-label="Очередь" onClick={open}>
        <ListMusic />
      </button>
      <Modal
        opened={full}
        closeOnEscape={!panel}
        trapFocus={!panel}
        onClose={() => showScreen("closed")}
        fullScreen
        padding={0}
        withCloseButton={false}
        aria-label="Сейчас играет"
        transitionProps={{ transition: "slide-up", duration: 230 }}
      >
        {full && (
          <section
            className="now-playing"
            style={{ "--h": t.coverHue ?? 22 } as React.CSSProperties}
          >
            <div className="now-inner">
              <div className="now-head">
                <button
                  aria-label="Свернуть плеер"
                  onClick={() => showScreen("closed")}
                >
                  <ChevronDown />
                </button>
                <b>{mode || "Сейчас играет"}</b>
                <PlayerPanels
                  panel={panel}
                  show={(next) => showScreen(next ?? "player")}
                  track={t}
                  open={() => {
                    showScreen("closed");
                    open();
                  }}
                />
              </div>
              <div
                className="now-art"
                onPointerDown={(e) => {
                  if (!e.isPrimary || e.button !== 0) return;
                  e.currentTarget.setPointerCapture(e.pointerId);
                  swipe.current = {
                    x: e.clientX,
                    y: e.clientY,
                    id: e.pointerId,
                  };
                }}
                onPointerCancel={() => (swipe.current = null)}
                onPointerUp={(e) => {
                  const p = swipe.current;
                  if (!p || p.id !== e.pointerId) return;
                  swipe.current = null;
                  const x = e.clientX - p.x,
                    y = e.clientY - p.y;
                  if (y > 70 && y > Math.abs(x) * 1.3) showScreen("closed");
                  else if (
                    Math.abs(x) > 55 &&
                    Math.abs(x) > Math.abs(y) * 1.3
                  ) {
                    const step = x < 0 ? 1 : -1;
                    if (i + step >= 0 && i + step < q.length) move(step);
                  }
                }}
              >
                <div className="now-record" aria-hidden="true">
                  <Vinyl playing={on}>
                    {t.cover ? <Cover t={t} /> : <span>B</span>}
                  </Vinyl>
                </div>
                <Cover key={t.id} t={t} size={1000} />
              </div>
              <div className={"now-title track-change " + change} key={t.id}>
                <div>
                  <small className="now-format">
                    {[t.format?.toUpperCase(), t.date?.slice(0, 4), t.origin]
                      .filter(Boolean)
                      .join(" · ")}
                  </small>
                  <h2 title={t.title}>{t.title}</h2>
                  <p>
                    <button
                      className="now-credit"
                      onClick={() =>
                        pick({ artist: performers(t)[0].key, list: [t] })
                      }
                    >
                      {t.artist}
                    </button>
                    {t.album && (
                      <>
                        {" "}
                        ·{" "}
                        <button
                          className="now-credit"
                          onClick={() => pick({ artist: "", list: [t] })}
                        >
                          {t.album}
                        </button>
                      </>
                    )}
                  </p>
                </div>
                <button
                  aria-label="Нравится"
                  aria-pressed={!!liked[identity(t)]?.liked}
                  onClick={() => like(t)}
                >
                  <Heart
                    fill={liked[identity(t)]?.liked ? "var(--orange)" : "none"}
                  />
                </button>
              </div>
              {controls}
              <div className="now-actions">
                <SleepMenu />
                {t.origin ? (
                  <SaveTrack key={t.id} track={t} api={api} />
                ) : (
                  <button
                    onClick={() => {
                      showScreen("closed");
                      preview(t);
                    }}
                  >
                    <Radio size={18} />
                    Радио
                  </button>
                )}
              </div>
            </div>
          </section>
        )}
      </Modal>
      {picked && (
        <Details
          key={picked.artist || picked.list[0]?.id}
          initial={picked}
          close={() => pick(null)}
        />
      )}
    </footer>
  );
}
