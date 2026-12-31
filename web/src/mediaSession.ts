import type { Track } from "./player";

export function connectMedia(
  audio: import("./transport").Transport,
  move: (step: number) => void,
  play: () => void,
  seek: (at: number) => void,
) {
  const session = navigator.mediaSession;
  if (!session) return () => {};
  const bind = (
    action: MediaSessionAction,
    handler: MediaSessionActionHandler,
  ) => {
    try {
      session.setActionHandler(action, handler);
    } catch {
      /* Partial browser support. */
    }
  };
  bind("play", play);
  bind("pause", () => audio.pause());
  bind("nexttrack", () => move(1));
  bind("previoustrack", () => move(-1));
  function jump(at: number) {
    if (Number.isFinite(audio.duration))
      seek(Math.max(0, Math.min(audio.duration, at)));
  }
  bind("seekto", ({ seekTime }) => {
    if (seekTime !== undefined) jump(seekTime);
  });
  bind("seekforward", ({ seekOffset }) =>
    jump(audio.currentTime + (seekOffset ?? 10)),
  );
  bind("seekbackward", ({ seekOffset }) =>
    jump(audio.currentTime - (seekOffset ?? 10)),
  );
  const sync = () => {
    session.playbackState = audio.paused ? "paused" : "playing";
    const duration = audio.duration;
    if (Number.isFinite(duration) && duration > 0)
      session.setPositionState?.({
        duration,
        position: Math.min(audio.currentTime, duration),
        playbackRate: 1,
      });
    else session.setPositionState?.();
  };
  for (const event of [
    "loadedmetadata",
    "playing",
    "pause",
    "seeked",
    "emptied",
  ])
    audio.addEventListener(event, sync);
  return (track: Track) => {
    if (typeof MediaMetadata !== "undefined")
      session.metadata = new MediaMetadata({
        title: track.title,
        artist: track.artist,
        album: track.album,
        artwork: track.cover
          ? [{ src: "/api/tracks/" + track.id + "/cover?size=1000" }]
          : [],
      });
  };
}
