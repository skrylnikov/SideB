export function parseLyrics(text: string) {
  const offset =
    Number(text.match(/\[offset:([+-]?\d{1,9})\]/i)?.[1] || 0) / 1000;
  return text
    .split(/\r?\n/)
    .flatMap((line) => {
      const stamps = [
        ...line.matchAll(/\[(\d{1,3}):([0-5]\d(?:\.\d{1,3})?)\]/g),
      ];
      const last = stamps.at(-1);
      if (!last) return [];
      const words = line.slice(last.index! + last[0].length).trim();
      return stamps.map(([, minutes, seconds]) => ({
        at: Number(minutes) * 60 + Number(seconds) - offset,
        words,
      }));
    })
    .sort((a, b) => a.at - b.at);
}
