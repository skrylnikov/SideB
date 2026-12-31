import { useEffect, useState } from "react";
import { Button, Checkbox, NumberInput } from "@mantine/core";
import { HardDrive, Network } from "lucide-react";

export type Status = {
  source: {
    mode: "all" | "selected" | "off";
    originals: number | null;
    indexed: number | null;
    bytes: number | null;
    withdrawing: number | null;
  } | null;
  enabled: boolean;
  available: boolean;
  running: boolean;
  quota_mib: number;
  revision: number;
  peers: number;
  bridges?: string[];
  editions?: number;
  cards: number;
  bytes: number;
  served: number;
  error: string | null;
};

const endpoint = "siftmesh/volunteer";
export const formatBytes = (n: number) => {
  const i = Math.min(4, Math.max(0, Math.floor(Math.log2(n) / 10)));
  return (
    (n / 1024 ** i).toLocaleString("ru", { maximumFractionDigits: 2 }) +
    " " +
    ["Б", "КиБ", "МиБ", "ГиБ", "ТиБ"][i]
  );
};
const modes = {
  all: "Вся библиотека",
  selected: "Выбранные альбомы",
  off: "Публикация выключена",
};

export function Volunteer({
  api,
  publications,
}: {
  publications: () => void;
  api: (path: string, body?: unknown, signal?: AbortSignal) => Promise<Status>;
}) {
  const [state, setState] = useState<Status>();
  const [quota, setQuota] = useState<number | string>(16);
  const [consent, setConsent] = useState(false);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState("");
  const [refresh, reload] = useState(0);
  const version = state?.revision;
  useEffect(() => {
    if (busy) return;
    const controller = new AbortController();
    let timer: number;
    async function read() {
      try {
        const data = await api(endpoint, undefined, controller.signal);
        if (controller.signal.aborted) return;
        if (data.revision !== version) {
          setQuota(data.quota_mib);
          setConsent(false);
        }
        setState(data);
        setError("");
        if (
          data.enabled ||
          data.source?.mode !== "off" ||
          data.source?.withdrawing
        )
          timer = window.setTimeout(read, 5000);
      } catch (e) {
        if (!controller.signal.aborted)
          setError(
            (e as Error).message || "Не удалось получить состояние сети.",
          );
      }
    }
    void read();
    return () => {
      controller.abort();
      window.clearTimeout(timer);
    };
  }, [api, busy, refresh, version]);

  const [problem, setProblem] = useState("");
  async function save(enabled: boolean) {
    if (!state || busy) return;
    setBusy(true);
    setProblem("");
    try {
      const updated = await api(endpoint, {
        enabled,
        quota_mib: enabled ? quota : state.quota_mib,
        consent: enabled && (state.enabled || consent),
        revision: state.revision,
      });
      setState(updated);
      setQuota(updated.quota_mib);
      setConsent(false);
    } catch (e) {
      setProblem((e as Error).message || "Не удалось сохранить настройку.");
    } finally {
      setBusy(false);
    }
  }
  const valid =
    typeof quota === "number" &&
    Number.isInteger(quota) &&
    quota >= 1 &&
    quota <= 1048576;
  const connected = state?.enabled && state.running && state.peers > 0;
  const label = !state?.enabled
    ? "Выключено"
    : !state.running
      ? "Ожидание запуска"
      : state.peers >= 2
        ? "В сети"
        : state.peers === 1
          ? "Один узел на связи"
          : "Подключение…";
  return (
    <section className="mesh-box volunteer">
      <div className="mesh-head">
        <h3>Источник · мои публикации</h3>
        <Button size="xs" variant="light" onClick={publications}>
          Настроить публикации
        </Button>
      </div>
      {state && (
        <div className="source-summary">
          <strong>
            {state.source
              ? modes[state.source.mode]
              : "Нет данных о публикациях"}
          </strong>
          {state.source?.originals != null && (
            <span>
              В индексе {state.source.indexed ?? 0} из {state.source.originals}{" "}
              · оригиналы {formatBytes(state.source.bytes ?? 0)}
            </span>
          )}
          {!!state.source?.withdrawing && (
            <span>К отзыву · {state.source.withdrawing}</span>
          )}
        </div>
      )}
      <p>
        Публикация своих треков и хранение чужих карточек включаются независимо.
        Оригиналы хранятся отдельно и не расходуют лимит сети.
      </p>
      <div className="mesh-head storage-title">
        <h3>Хранилище сети</h3>
        {state && (
          <span
            className={connected ? "volunteer-state online" : "volunteer-state"}
          >
            {label}
          </span>
        )}
      </div>
      {!state && !error && <p role="status">Получаем настройки…</p>}
      {error && (
        <div className="mesh-actions">
          <p role="alert">{error}</p>
          <Button variant="light" onClick={() => reload((v) => v + 1)}>
            Повторить
          </Button>
        </div>
      )}
      {state && (
        <>
          <p>
            Здесь вы выделяете место для публичных метаданных других участников.
            SideB получает часть карточек напрямую у хранителей. Копии доступны
            для поиска на этом сервере без входящего порта.
          </p>
          <div className="volunteer-body">
            <div>
              <h4>
                <Network size={18} /> Что передаётся
              </h4>
              <p>
                Только публичные карточки участников с исполнителем, треком,
                альбомом, годом, идентификаторами и подписями. Хранение не
                публикует ваши треки. Аудио и история прослушивания остаются на
                сервере.
              </p>
              <p>
                Хранители видят IP сервера и отдельный идентификатор хранителя.
                Фоновый обмен использует интернет и продолжается при закрытом
                браузере. После перезапуска SideB подключится автоматически.
              </p>
              <p>
                При отключении SideB остановит обмен и удалит кеш карточек. Ключ
                хранителя сохранится для следующего подключения.
              </p>
            </div>
            <div className="volunteer-storage">
              <h4>
                <HardDrive size={18} /> Место на сервере
              </h4>
              <NumberInput
                label="Место для чужих карточек, МиБ"
                min={1}
                max={1048576}
                allowDecimal={false}
                allowNegative={false}
                value={quota}
                onChange={setQuota}
                disabled={busy}
              />
              <div className="quota-options">
                {[2, 10, 20].map((n) => (
                  <Button
                    key={n}
                    size="compact-xs"
                    variant={quota === n * 1024 ? "filled" : "light"}
                    disabled={busy}
                    onClick={() => setQuota(n * 1024)}
                  >
                    {n} ГиБ
                  </Button>
                ))}
              </div>
              <p>
                {valid
                  ? "Лимит · " + formatBytes(Number(quota) * 1024 ** 2)
                  : "Введите от 1 до 1 048 576 МиБ"}
                . Место расходуется постепенно, включая базу и журнал.
              </p>
              {state.enabled && (
                <progress
                  aria-label="Занято хранилищем"
                  max={state.quota_mib * 1024 ** 2}
                  value={state.bytes}
                />
              )}
              {state.enabled && (
                <dl>
                  <dt>Занято</dt>
                  <dd>
                    {formatBytes(state.bytes)} из{" "}
                    {formatBytes(state.quota_mib * 1024 ** 2)}
                  </dd>
                  <dt>Узлы на связи</dt>
                  <dd>{state.peers}</dd>
                  <dt>Чужие карточки</dt>
                  <dd>{state.cards}</dd>
                </dl>
              )}
            </div>
          </div>
          {!state.available && (
            <p role="alert">
              Установите siftmesh-node с поддержкой сетевого хранилища на сервер
              SideB.
            </p>
          )}
          {state.error && <p role="alert">{state.error}</p>}
          {!state.enabled && (
            <Checkbox
              label="Разрешаю этому серверу получать и хранить публичные карточки участников SiftMesh"
              checked={consent}
              disabled={busy || !state.available}
              onChange={(e) => setConsent(e.currentTarget.checked)}
            />
          )}
          {problem && <p role="alert">{problem}</p>}
          <div className="mesh-actions">
            {state.enabled ? (
              <>
                <Button
                  variant="light"
                  disabled={busy}
                  onClick={() => save(false)}
                >
                  Отключить и очистить кеш
                </Button>
                {quota !== state.quota_mib && (
                  <Button
                    disabled={busy || !valid || !state.available}
                    onClick={() => save(true)}
                  >
                    Применить лимит
                  </Button>
                )}
              </>
            ) : (
              <Button
                disabled={
                  !state.available || busy || !consent || !valid || !!error
                }
                onClick={() => save(true)}
              >
                Включить хранение
              </Button>
            )}
          </div>
        </>
      )}
    </section>
  );
}
