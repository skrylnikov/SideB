import { useState, useEffect } from "react";
import { type Uploads, type Job, DownloadsList } from "./DownloadsList";
import { api, run } from "./api";
import { Button, TextInput, Checkbox } from "@mantine/core";
import { Lookup } from "./ReleaseLookup";

export default function Downloads() {
  const [magnet, showMagnet] = useState(false);
  const [uploads, setUploads] = useState<Uploads>();
  const [jobs, set] = useState<Job[]>(),
    [revision, reload] = useState(0),
    [stale, setStale] = useState(false),
    [uri, input] = useState(""),
    [ok, check] = useState(false);
  useEffect(() => {
    let timer: number;
    const controller = new AbortController();
    const { signal } = controller;
    async function poll() {
      try {
        const [data, stats] = await Promise.all([
          api("jobs", undefined, signal),
          api("jobs/uploads", undefined, signal).catch(() => undefined),
        ]);
        if (!signal.aborted) {
          set(data);
          setUploads(stats);
          setStale(false);
        }
      } catch {
        if (!signal.aborted) setStale(true);
      } finally {
        if (!signal.aborted) timer = window.setTimeout(poll, 2000);
      }
    }
    void poll();
    return () => {
      controller.abort();
      clearTimeout(timer);
    };
  }, [revision]);
  return (
    <>
      <div className="dl-heading">
        <h1>Загрузки</h1>
        <Button
          variant="light"
          onClick={() => showMagnet(!magnet)}
          aria-expanded={magnet}
        >
          Добавить magnet
        </Button>
      </div>
      {magnet && (
        <section className="panel">
          <form
            onSubmit={(e) => {
              e.preventDefault();
              run(async () => {
                await api("jobs", { magnet: uri, authorized: ok });
                input("");
                check(false);
                showMagnet(false);
                reload((n) => n + 1);
              });
            }}
          >
            <TextInput
              required
              placeholder="magnet:?xt=urn:btih:…"
              value={uri}
              onChange={(e) => input(e.target.value)}
            />
            <Checkbox
              my="md"
              checked={ok}
              onChange={(e) => check(e.target.checked)}
              label="У меня есть право скачать и раздавать этот материал"
            />
            <Button type="submit" disabled={!ok || !uri}>
              Добавить в очередь
            </Button>
          </form>
        </section>
      )}
      {stale && (
        <p role="status">Статистика устарела. Повторяем подключение…</p>
      )}
      {!jobs && !stale && <p role="status">Получаем статистику…</p>}
      {jobs && (
        <DownloadsList
          jobs={jobs}
          uploads={uploads}
          action={(j) =>
            run(async () => {
              const pause = ["queued", "active"].includes(j.status);
              await api(
                "jobs/" + j.id + "/" + (pause ? "pause" : "resume"),
                {},
              );
              reload((n) => n + 1);
            })
          }
        />
      )}
      <section className="panel">
        <h3>RuTracker</h3>
        <Lookup provider="rutracker" />
      </section>
    </>
  );
}
