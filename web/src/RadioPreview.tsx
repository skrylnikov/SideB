import { atom } from "nanostores";
import { type Track, library, tune, start, shuffle } from "./player";
import { type Picked, recommend } from "./radio";
import { Radio, Play, RefreshCw } from "lucide-react";
import { useStore } from "@nanostores/react";
import { Modal, Button } from "@mantine/core";
import { Cover } from "./Cover";

const radio = atom<{ seed: Track; picks: Picked[] } | null>(null);

export function preview(seed: Track) {
  radio.set({ seed, picks: recommend(seed, library.get()) });
}

export function RadioButton({ track }: { track: Track }) {
  return (
    <button
      className="radio"
      title="Радио по треку"
      aria-label={"Радио по треку " + track.title}
      onClick={() => preview(track)}
    >
      <Radio size={19} />
    </button>
  );
}

export function RadioPreview() {
  const selection = useStore(radio);
  const close = () => radio.set(null);
  const tracks = useStore(library);
  const available = new Set(selection ? tracks.map((t) => t.id) : []);
  const picks = selection?.picks.filter((p) => available.has(p.track.id)) ?? [];
  return (
    <Modal
      opened={!!selection}
      title="Радио по треку"
      onClose={close}
      size="lg"
    >
      {selection && (
        <>
          <Button
            onClick={() => {
              tune("Для меня", false, selection.seed);
              close();
            }}
          >
            Волна по треку
          </Button>
          <h3>
            {selection.seed.artist} — {selection.seed.title}
          </h3>
          {picks.length ? (
            <>
              <p>Запуск заменит очередь. Исходный трек в подборку не входит.</p>
              <div className="radio-actions">
                <Button
                  leftSection={<Play size={15} />}
                  onClick={() => {
                    start(picks.map((p) => p.track));
                    close();
                  }}
                >
                  Слушать · {picks.length}
                </Button>
                <button onClick={() => preview(selection.seed)}>
                  <RefreshCw size={16} />
                  Обновить
                </button>
              </div>
              {picks.map(({ track, reason }) => (
                <div key={track.id} className="flex radio-pick">
                  <Cover t={track} />
                  <div>
                    <b>{track.title}</b>
                    <small>{track.artist || "Без исполнителя"}</small>
                    <small>{reason}</small>
                  </div>
                </div>
              ))}
            </>
          ) : (
            <>
              <p>
                В библиотеке пока нет других записей этого исполнителя или
                жанра. Уточните жанр и исполнителя в редакторе трека.
              </p>
              <Button
                disabled={!tracks.length}
                onClick={() => {
                  shuffle();
                  close();
                }}
              >
                Перемешать всё
              </Button>
            </>
          )}
        </>
      )}
    </Modal>
  );
}
