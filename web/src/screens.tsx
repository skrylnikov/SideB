import { lazy, Suspense, type ComponentType } from "react";

function Unavailable() {
  return (
    <p role="alert">
      Не удалось загрузить раздел.{" "}
      <button onClick={() => location.reload()}>Обновить страницу</button>
    </p>
  );
}

function screen<P extends object>(
  load: () => Promise<{ default: ComponentType<P> }>,
) {
  const Page = lazy(() => load().catch(() => ({ default: Unavailable })));
  return function Screen(props: P) {
    return (
      <Suspense fallback={<p role="status">Загрузка…</p>}>
        <Page {...props} />
      </Suspense>
    );
  };
}

export const Operations = screen(() => import("./Operations"));
export const ListeningLab = screen(() => import("./ListeningLab"));
export const Downloads = screen(() => import("./Downloads"));
export const SettingsPage = screen(() => import("./SettingsPage"));
export const SiftMesh = screen(() => import("./SiftMesh"));
export const GlobalSearch = screen(() => import("./GlobalSearch"));
export const History = screen(() => import("./History"));
export const AlbumMatch = screen(() => import("./AlbumMatch"));
export const Details = screen(() => import("./LibraryDetails"));
