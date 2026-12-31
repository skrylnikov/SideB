// Keep the CSS cascade independent of the order in which screens are imported.
import "./volunteer.css";
import "./downloads.css";
import "./artistProfile.css";
import "./nowPlaying.css";
import "./collection.css";
import "./operations.css";
import "./mesh.css";
import "./mesh-map.css";
import "./copies.css";
import "./lab.css";
import "./wave.css";
import "@mantine/core/styles.css";
import "./style.css";
import "./library.css";

import { useState, useEffect } from "react";
import { run, api, refresh, signed, scan } from "./api";
import { message } from "./player";
import {
  PasswordInput,
  Button,
  useMantineColorScheme,
  Drawer,
  MantineProvider,
  createTheme,
} from "@mantine/core";
import { SettingsPage, Operations, ListeningLab, Downloads } from "./screens";
import {
  House,
  Search,
  Music2,
  Disc3,
  Mic2,
  ListMusic,
  Heart,
  History as HistoryIcon,
  ChartNoAxesColumn,
  Globe,
  ArrowDownToLine,
  Settings,
  ChevronDown,
  Activity,
  ListChecks,
  Sun,
  Monitor,
  Moon,
  Menu as MenuIcon,
  X,
} from "lucide-react";
import { useMediaQuery } from "@mantine/hooks";
import { useStore } from "@nanostores/react";
import { syncError } from "./listener";
import { CatalogPreferences } from "./Metadata";
import { Collection } from "./LibraryView";
import { RadioPreview } from "./RadioPreview";
import { Player } from "./PlayerBar";
import { createRoot } from "react-dom/client";

function Logo() {
  return (
    <strong className="logo">
      <span />
      SideB
    </strong>
  );
}

function LoginVinyl() {
  return (
    <div className="vinyl">
      <div>B</div>
    </div>
  );
}

function Login() {
  const [p, set] = useState("");
  return (
    <section className="login">
      <LoginVinyl />
      <form
        onSubmit={(e) => {
          e.preventDefault();
          run(async () => {
            await api("login", p);
            message.set("");
            await refresh();
          });
        }}
      >
        <Logo />
        <h1>Моя музыка</h1>
        <PasswordInput
          placeholder="Пароль владельца"
          value={p}
          onChange={(e) => set(e.target.value)}
          autoComplete="current-password"
          required
        />
        <Button fullWidth type="submit">
          Войти
        </Button>
      </form>
    </section>
  );
}

function isSettingsHash(hash: string) {
  return (
    hash === "#quality" || hash === "#settings" || hash.startsWith("#settings/")
  );
}

function readRoute() {
  const hash = location.hash;
  const page =
    hash === "#metadata"
      ? 6
      : isSettingsHash(hash)
        ? 5
        : hash === "#lab"
          ? 4
          : hash === "#operations"
            ? 3
            : 0;
  return { page, hash };
}

const sections = [
  ["Главная", House],
  ["Поиск", Search],
  ["Треки", Music2],
  ["Альбомы", Disc3],
  ["Исполнители", Mic2],
  ["Плейлисты", ListMusic],
  ["Любимые", Heart],
  ["История", HistoryIcon],
  ["Статистика", ChartNoAxesColumn],
  ["SiftMesh", Globe],
] as const;

function Navigation({
  page,
  group,
  open,
}: {
  page: number;
  group: string;
  open: (page: number, group?: string) => void;
}) {
  const compact = useMediaQuery("(max-width: 850px)");
  const [opened, show] = useState(false);
  const { colorScheme, setColorScheme } = useMantineColorScheme();
  const management = page >= 3;
  const [expanded, expand] = useState(management);
  function go(n: number, section?: string) {
    show(false);
    open(n, section);
  }
  const links = (
    <div className="rail" role="navigation" aria-label="Разделы SideB">
      {!compact && <Logo />}
      {sections.map(([name, Icon]) => (
        <div key={name}>
          {name === "Треки" && <div className="rail-label">Медиатека</div>}
          <button
            aria-current={
              page === 0 && (group === "Результаты" ? "Поиск" : group) === name
                ? "page"
                : undefined
            }
            onClick={() => go(0, name)}
          >
            <Icon size={18} />
            {name}
          </button>
        </div>
      ))}
      <div className="rail-end">
        <button
          aria-current={page === 1 ? "page" : undefined}
          onClick={() => go(1)}
        >
          <ArrowDownToLine size={18} />
          Загрузки
        </button>
        <button aria-expanded={expanded} onClick={() => expand(!expanded)}>
          <Settings size={18} />
          Управление
          <ChevronDown size={15} />
        </button>
        {expanded &&
          (
            [
              [3, "Операции", Activity],
              [6, "Метаданные", ListChecks],
              [5, "Настройки", Settings],
            ] as const
          ).map(([id, name, Icon]) => (
            <button
              key={id}
              aria-current={page === id ? "page" : undefined}
              onClick={() => go(id)}
            >
              <Icon size={17} />
              {name}
            </button>
          ))}
        <div className="theme-switch" role="group" aria-label="Оформление">
          {(
            [
              ["light", "Светлая тема", Sun],
              ["auto", "Системная тема", Monitor],
              ["dark", "Тёмная тема", Moon],
            ] as const
          ).map(([value, label, Icon]) => (
            <button
              key={value}
              title={label}
              aria-label={label}
              aria-pressed={colorScheme === value}
              onClick={() => setColorScheme(value)}
            >
              <Icon size={18} />
            </button>
          ))}
        </div>
      </div>
    </div>
  );
  return compact ? (
    <>
      <div className="mobile-bar">
        <button
          aria-label="Меню"
          aria-expanded={opened}
          onClick={() => show(true)}
        >
          <MenuIcon />
        </button>
        <Logo />
        <button aria-label="Поиск" onClick={() => go(0, "Поиск")}>
          <Search />
        </button>
      </div>
      <Drawer
        opened={opened}
        onClose={() => show(false)}
        title={<Logo />}
        size={280}
        returnFocus={false}
        closeButtonProps={{ "aria-label": "Закрыть меню" }}
      >
        {links}
      </Drawer>
    </>
  ) : (
    <aside>{links}</aside>
  );
}

function App() {
  const offline = useStore(syncError);
  const auth = useStore(signed),
    error = useStore(message),
    status = useStore(scan);
  const [{ page, hash }, setRoute] = useState(readRoute);
  const [group, tab] = useState(
    location.hash.startsWith("#siftmesh") ? "SiftMesh" : "Главная",
  );
  useEffect(() => {
    function navigate() {
      window.dispatchEvent(new Event("sideb-navigate"));
      if (location.hash.startsWith("#siftmesh")) tab("SiftMesh");
      setRoute(readRoute());
    }
    window.addEventListener("hashchange", navigate);
    return () => window.removeEventListener("hashchange", navigate);
  }, []);
  function openPage(next: number, section?: string) {
    if (section) tab(section);
    window.dispatchEvent(new Event("sideb-navigate"));
    if (next !== page) {
      const current = readRoute();
      const hash =
        next === 6
          ? "#metadata"
          : next === 5
            ? "#settings"
            : next === 3
              ? "#operations"
              : "";
      if (hash || current.page >= 3 || current.hash.startsWith("#siftmesh"))
        history.replaceState(
          null,
          "",
          location.pathname + location.search + hash,
        );
      setRoute({ page: next, hash });
    }
    window.scrollTo(0, 0);
  }
  useEffect(() => {
    run(refresh);
  }, []);
  useEffect(() => {
    if (auth) {
      const timer = setInterval(
        () => run(refresh),
        status === "running" ? 1200 : 20000,
      );
      return () => clearInterval(timer);
    }
  }, [auth, status]);
  return (
    <>
      {error && (
        <button className="error" onClick={() => message.set("")}>
          {error}
          <X size={18} />
        </button>
      )}
      {auth === null ? (
        <Logo />
      ) : !auth ? (
        <Login />
      ) : (
        <>
          <Navigation page={page} group={group} open={openPage} />
          <main key={page}>
            {offline && (
              <p role="alert">
                Профиль не синхронизирован. Повторим отправку автоматически.
              </p>
            )}
            {page === 5 ? (
              <SettingsPage
                api={api}
                refresh={refresh}
                hash={hash}
                metadata={<CatalogPreferences />}
              />
            ) : page === 3 ? (
              <Operations api={api} />
            ) : page === 4 ? (
              <ListeningLab />
            ) : page === 1 ? (
              <Downloads />
            ) : (
              <Collection
                key={page}
                group={page === 6 ? "Альбомы" : page === 2 ? "Очередь" : group}
                changeGroup={(next) => openPage(0, next)}
                review={page === 6}
                upNext={page === 2}
              />
            )}
          </main>
          <RadioPreview />
          <Player open={() => openPage(2)} />
        </>
      )}
    </>
  );
}

createRoot(document.getElementById("root")!).render(
  <MantineProvider
    defaultColorScheme="auto"
    theme={createTheme({
      respectReducedMotion: true,
      primaryColor: "dark",
      defaultRadius: "md",
      fontFamily: '-apple-system, BlinkMacSystemFont, "Segoe UI", sans-serif',
    })}
  >
    <App />
  </MantineProvider>,
);
