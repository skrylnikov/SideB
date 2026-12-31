import { useMemo, useState } from "react";
import {
  Button,
  Checkbox,
  Modal,
  Select,
  Textarea,
  SegmentedControl,
} from "@mantine/core";
import type { Track, Participant } from "./player";

const labels = {
  main: "Основной исполнитель",
  featured: "Приглашённый исполнитель",
  composer: "Композитор",
  member: "Участник группы",
};
export type CreditFilter = {
  role: Participant["role"] | null;
  participant: string | null;
  collaboration: boolean;
};
export const initialCredits: CreditFilter = {
  role: null,
  participant: null,
  collaboration: false,
};
type FilterProps = {
  value: CreditFilter;
  change: (value: CreditFilter) => void;
};
export function CreditFilters({
  tracks,
  value,
  change,
}: FilterProps & { tracks: Track[] }) {
  const people = useMemo(() => {
    const all = new Map<string, string>();
    for (const t of tracks)
      for (const p of t.participants ?? []) {
        if (!value.role || value.role === p.role || p.key === value.participant)
          all.set(p.key, p.name);
      }
    const seen = new Set<string>(),
      duplicates = new Set<string>();
    for (const name of all.values()) {
      if (seen.has(name)) duplicates.add(name);
      seen.add(name);
    }
    return [...all]
      .map(([key, name]) => ({
        value: key,
        label: duplicates.has(name)
          ? name + " · " + (key.startsWith("id:") ? key.slice(3) : "без ID")
          : name,
      }))
      .sort((a, b) => a.label.localeCompare(b.label, "ru"));
  }, [tracks, value.role, value.participant]);
  return (
    <div className="credit-filters">
      <Select
        label="Роль"
        placeholder="Все роли"
        clearable
        value={value.role}
        data={Object.entries(labels).map(([value, label]) => ({
          value,
          label,
        }))}
        onChange={(role) =>
          change({
            ...value,
            role: role as CreditFilter["role"],
          })
        }
      />
      <Select
        label="Участник"
        searchable
        clearable
        limit={40}
        placeholder="Все участники"
        value={value.participant}
        data={people}
        onChange={(participant) => change({ ...value, participant })}
        nothingFoundMessage="Нет участников с такой ролью"
      />
      <Checkbox
        label="Совместные треки"
        checked={value.collaboration}
        onChange={(e) =>
          change({ ...value, collaboration: e.currentTarget.checked })
        }
      />
      {(value.participant || value.role || value.collaboration) && (
        <Button
          size="xs"
          variant="subtle"
          onClick={() => change(initialCredits)}
        >
          Сбросить роли
        </Button>
      )}
    </div>
  );
}

export function CreditLabels({
  track,
  change,
}: Pick<FilterProps, "change"> & { track: Track }) {
  return (
    <div className="credit-labels">
      {track.participants?.map((p, i) => {
        const group =
          p.via && track.artists?.find((a) => a.key === p.via)?.name;
        const label = group ? "В составе " + group : labels[p.role];
        return (
          <button
            key={i}
            title={"Найти по роли · " + label}
            onClick={() =>
              change({ participant: p.key, role: p.role, collaboration: false })
            }
          >
            <span>{p.role === "featured" ? "feat." : label}</span> {p.name}
          </button>
        );
      })}
    </div>
  );
}

const lines = (text: string) =>
  text
    .split("\n")
    .map((v) => v.trim())
    .filter(Boolean);
export function EditParticipants({
  track,
  version,
  api,
  close,
  refresh,
}: {
  track: Track;
  version: number;
  api: (path: string, data: unknown) => Promise<unknown>;
  close: () => void;
  refresh: () => Promise<void>;
}) {
  const people = track.participants ?? [];
  const names = (role: Participant["role"]) =>
    people
      .filter((p) => p.role === role)
      .map((p) => p.name)
      .join("\n");
  const [main, setMain] = useState(names("main")),
    [featured, setFeatured] = useState(names("featured")),
    [composer, setComposer] = useState(names("composer"));
  const [manual, setManual] = useState(track.artistSource === "track"),
    [custom, setCustom] = useState(track.composerOverride != null);
  const [reset, clear] = useState(false),
    [resetComposers, clearComposers] = useState(false);
  const [tab, switchTab] = useState("track");
  const artists = track.artists ?? [];
  const [artist, choose] = useState(artists[0]?.key);
  const [members, edit] = useState<Record<string, string>>({});
  const roster =
    members[artist] ??
    people
      .filter((p) => p.via === artist)
      .map((p) => p.name)
      .join("\n");
  const [error, fail] = useState(""),
    [busy, working] = useState(false);
  const group = tab === "group";
  async function save() {
    working(true);
    fail("");
    try {
      const performers = [
        ...lines(main).map((name) => ({ name, role: "main" })),
        ...lines(featured).map((name) => ({ name, role: "featured" })),
      ];
      const edit = group
        ? { kind: "group", artist, names: lines(roster) }
        : {
            kind: "track",
            performers: manual && !reset ? performers : null,
            composers: custom && !resetComposers ? lines(composer) : null,
          };
      await api("siftmesh/recordings/participants", {
        version,
        id: track.id,
        edit,
      });
      await refresh();
      close();
    } catch (e) {
      fail((e as Error).message);
      working(false);
    }
  }
  return (
    <Modal opened title="Участники" size="md" onClose={close}>
      <strong>
        {track.artist} — {track.title}
      </strong>
      <div>{track.album || "Вне издания"}</div>
      {!!artists.length && (
        <SegmentedControl
          fullWidth
          mt="md"
          value={tab}
          onChange={(v) => {
            switchTab(v);
            fail("");
          }}
          data={[
            { value: "track", label: "Участие в записи" },
            { value: "group", label: "Состав группы" },
          ]}
        />
      )}
      {group ? (
        <>
          <Select
            label="Группа"
            mt="sm"
            allowDeselect={false}
            comboboxProps={{ withinPortal: false }}
            searchable
            limit={40}
            data={artists.map((a) => ({ value: a.key, label: a.name }))}
            value={artist}
            onChange={(v) => v && choose(v)}
          />
          <Textarea
            mt="sm"
            autosize
            minRows={3}
            label="Участники группы"
            description="По одному имени на строку. Очистите список, чтобы удалить связь."
            value={roster}
            onChange={(e) => edit({ ...members, [artist]: e.target.value })}
          />
          <p>
            Состав действует для всей библиотеки. Он помогает найти записи
            группы по имени участника. Участие в конкретном треке указывается
            отдельно.
          </p>
        </>
      ) : (
        <>
          <p>
            По одному имени на строку. Изменения действуют только для этого
            файла и сохраняются при пересканировании.
          </p>
          {reset ? (
            <p>
              После сохранения SideB снова определит исполнителей автоматически.
            </p>
          ) : (
            <>
              <Textarea
                autosize
                label="Основные исполнители"
                value={main}
                onChange={(e) => {
                  setMain(e.target.value);
                  setManual(true);
                }}
              />
              <Textarea
                mt="sm"
                autosize
                label="Приглашённые исполнители (feat.)"
                value={featured}
                onChange={(e) => {
                  setFeatured(e.target.value);
                  setManual(true);
                }}
              />
            </>
          )}
          {manual && (
            <Button
              variant="subtle"
              size="compact-xs"
              mt="xs"
              onClick={() => clear(!reset)}
            >
              {reset
                ? "Отменить сброс исполнителей"
                : "Вернуть авторазбор исполнителей"}
            </Button>
          )}
          {resetComposers ? (
            <p>После сохранения композиторы будут взяты из тегов.</p>
          ) : (
            <Textarea
              mt="sm"
              autosize
              label="Композиторы"
              description={custom ? "Задано вручную" : "Из тегов файла"}
              value={composer}
              onChange={(e) => {
                setComposer(e.target.value);
                setCustom(true);
              }}
            />
          )}
          {custom && (
            <Button
              variant="subtle"
              size="compact-xs"
              mt="xs"
              onClick={() => clearComposers(!resetComposers)}
            >
              {resetComposers
                ? "Отменить сброс композиторов"
                : "Вернуть композиторов из тегов"}
            </Button>
          )}
        </>
      )}
      {error && <p role="alert">{error}</p>}
      <div className="mesh-actions">
        <Button loading={busy} onClick={save}>
          {group ? "Сохранить состав" : "Сохранить участников"}
        </Button>
        <Button variant="subtle" onClick={close}>
          Отмена
        </Button>
      </div>
    </Modal>
  );
}
