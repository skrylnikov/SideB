import type { Track } from "./player";
export type Entry = Pick<
  Track,
  "artist" | "artistIds" | "credits" | "title" | "recording" | "disc" | "track"
> & { seconds: number };
export type Edition = Pick<
  Track,
  | "release"
  | "album"
  | "albumArtist"
  | "albumArtistIds"
  | "date"
  | "releaseGroup"
> & {
  genre?: string;
  count: number;
  country: string;
  label: string;
  tracks: Entry[];
};
export const normalize = (s: string) =>
  s
    .toLowerCase()
    .normalize("NFC")
    .replaceAll("ё", "е")
    .replace(/[^\p{L}\p{N}]+/gu, "");
const number = (s: string) => parseInt(s, 10) || 0;
// Some catalogues list only the album artist on collaborative tracks.
function leadOnly(f: Track, t: Entry, edition: Edition) {
  const [first, ...others] = f.artist.split(";");
  const credit = (s: string) => s.trim().replace(/\s+/gu, " ").toLowerCase();
  const lead = credit(first);
  return (
    !!lead &&
    others.some((name) => name.trim()) &&
    lead === credit(t.artist) &&
    lead === credit(edition.albumArtist || "") &&
    lead === credit(f.albumArtist || "") &&
    !!f.album &&
    credit(f.album) === credit(edition.album || "") &&
    (!t.credits || t.credits.every((c) => credit(c.name) === lead)) &&
    !!number(f.track) &&
    (number(f.disc) || 1) === number(t.disc) &&
    f.duration > 0 &&
    t.seconds > 0 &&
    Math.abs(f.duration - t.seconds) <= 3 &&
    (!f.artistIds || f.artistIds === t.artistIds) &&
    (!f.albumArtistIds || f.albumArtistIds === edition.albumArtistIds) &&
    (!f.releaseGroup || f.releaseGroup === edition.releaseGroup) &&
    (!f.date ||
      !edition.date ||
      f.date.slice(0, 4) === edition.date.slice(0, 4))
  );
}
export function suggest(files: Track[], edition: Edition) {
  const choices = files.map((f) => {
    if (f.source === "manual" || (f.release && f.release !== edition.release))
      return -1;
    const candidates = edition.tracks
      .map((t, i) => ({ t, i }))
      .filter(({ t }) => {
        if (!t.recording || !t.title) return false;
        if (f.recording) return f.recording === t.recording;
        if (!normalize(f.title) || normalize(f.title) !== normalize(t.title))
          return false;
        if (
          f.artist &&
          normalize(f.artist) !== normalize(t.artist) &&
          !leadOnly(f, t, edition)
        )
          return false;
        if (number(f.disc) && number(f.disc) !== number(t.disc)) return false;
        if (number(f.track) && number(f.track) !== number(t.track))
          return false;
        return (
          !f.duration || !t.seconds || Math.abs(f.duration - t.seconds) <= 4
        );
      });
    return candidates.length === 1 ? candidates[0].i : -1;
  });
  return choices.map((i) =>
    choices.indexOf(i) === choices.lastIndexOf(i) ? i : -1,
  );
}
