import {
  type Track,
  enqueue,
  sleep,
  setSleep,
  queue,
  index,
  library,
  pauseForConnect,
  position,
  start,
} from "./player";
import { Menu, Modal, Button } from "@mantine/core";
import { ListPlus, Moon, MonitorSmartphone } from "lucide-react";
import { useStore } from "@nanostores/react";
import { useState } from "react";
import { api } from "./api";
import { time } from "./Cover";

export function QueueMenu({
  track,
  add,
}: {
  track: Track;
  add: (tracks: Track[]) => void;
}) {
  return (
    <Menu position="bottom-end">
      <Menu.Target>
        <button aria-label="Добавить в очередь" title="В очередь или плейлист">
          <ListPlus size={19} />
        </button>
      </Menu.Target>
      <Menu.Dropdown>
        <Menu.Item onClick={() => enqueue(track, true)}>
          Играть следующим
        </Menu.Item>
        <Menu.Item onClick={() => enqueue(track, false)}>
          В конец очереди
        </Menu.Item>
        {!track.meshVersion && (
          <Menu.Item onClick={() => add([track])}>В плейлист</Menu.Item>
        )}
      </Menu.Dropdown>
    </Menu>
  );
}

export function SleepMenu() {
  const timer = useStore(sleep);
  const label =
    typeof timer === "number"
      ? "До " +
        new Date(timer).toLocaleTimeString("ru", {
          hour: "2-digit",
          minute: "2-digit",
        })
      : timer === "track"
        ? "До конца трека"
        : timer === "album"
          ? "До конца альбома"
          : "Таймер сна";
  return (
    <Menu position="bottom-start">
      <Menu.Target>
        <button className="sleep-button" aria-label="Таймер сна">
          <Moon size={16} />
          {label}
        </button>
      </Menu.Target>
      <Menu.Dropdown>
        {[15, 30, 45, 60].map((m) => (
          <Menu.Item key={m} onClick={() => setSleep(Date.now() + m * 60000)}>
            Через {m} мин
          </Menu.Item>
        ))}
        <Menu.Item onClick={() => setSleep("track")}>До конца трека</Menu.Item>
        <Menu.Item onClick={() => setSleep("album")}>
          До конца альбома
        </Menu.Item>
        {timer !== null && (
          <Menu.Item onClick={() => setSleep(null)}>Отменить таймер</Menu.Item>
        )}
      </Menu.Dropdown>
    </Menu>
  );
}

type Offer = {
  id: string;
  source: "web" | "ios";
  ids: string[];
  index: number;
  seconds: number;
};

export function Connect() {
  const [opened, open] = useState(false);
  const [offer, show] = useState<Offer | null>();
  const [busy, lock] = useState(false);
  const [notice, tell] = useState("");
  const q = useStore(queue),
    i = useStore(index),
    tracks = useStore(library);
  const local = new Map(tracks.map((t) => [t.id, t]));
  const song = offer && local.get(offer.ids[offer.index]);
  async function perform(task: () => Promise<void>) {
    if (busy) return;
    lock(true);
    tell("");
    try {
      await task();
    } catch (e) {
      show(undefined);
      tell(e instanceof Error ? e.message : "Ошибка передачи");
    } finally {
      lock(false);
    }
  }
  function refreshOffer() {
    void perform(async () => show(await api("connect")));
  }
  function send() {
    void perform(async () => {
      if (!q[i] || q.some((id) => !local.has(id)))
        throw Error("Для передачи все треки должны быть в библиотеке сервера.");
      pauseForConnect();
      const next = await api("connect", {
        action: "publish",
        previous: offer?.id,
        queue: { source: "web", ids: q, index: i, seconds: position.get() },
      });
      show(next);
      tell(
        "На втором устройстве откройте SideB Connect и нажмите «Продолжить здесь». Передача доступна 30 минут.",
      );
    });
  }
  function receive(item: Offer) {
    void perform(async () => {
      const list = item.ids.map((id) => local.get(id));
      if (!list.every((t): t is Track => !!t))
        throw Error(
          "Некоторые треки недоступны. Обновите библиотеку и повторите.",
        );
      await api("connect", { action: "claim", id: item.id });
      start(
        list,
        item.index,
        Math.max(0, Math.min(item.seconds, list[item.index].duration - 0.5)),
      );
      show(null);
      open(false);
    });
  }
  return (
    <>
      <button
        onClick={() => {
          open(true);
          refreshOffer();
        }}
      >
        <MonitorSmartphone size={18} />
        SideB Connect
      </button>
      <Modal
        opened={opened}
        onClose={() => {
          if (!busy) open(false);
        }}
        title="SideB Connect"
        centered
      >
        {offer ? (
          <section>
            <small>
              {offer.source === "ios" ? "iPhone" : "Браузер"} ·{" "}
              {offer.index + 1} из {offer.ids.length} · {time(offer.seconds)}
            </small>
            <h3>{song?.title || "Нет в библиотеке"}</h3>
            <p>{song?.artist}</p>
            <Button
              fullWidth
              disabled={busy || !song}
              onClick={() => receive(offer)}
            >
              Продолжить здесь
            </Button>
            <p>Текущая очередь будет заменена.</p>
          </section>
        ) : (
          offer === null && (
            <p>
              Нет ожидающих передач. Чтобы продолжить здесь, отправьте очередь
              со второго устройства.
            </p>
          )
        )}
        {notice && <p role="status">{notice}</p>}
        {q[i] && offer !== undefined && (
          <>
            <p>Передача поставит этот плеер на паузу.</p>
            <Button variant="light" fullWidth disabled={busy} onClick={send}>
              {offer ? "Заменить передачу" : "Передать очередь"}
            </Button>
          </>
        )}
        <Button
          variant="subtle"
          fullWidth
          loading={busy}
          onClick={refreshOffer}
        >
          Обновить
        </Button>
      </Modal>
    </>
  );
}
