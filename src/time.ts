// Calendar dates without a time zone database: everything here is UTC.

/** Seconds since the epoch as `2026-09-26T10:36:28Z`. */
export function iso8601(seconds: number): string {
  const d = new Date(Math.floor(seconds) * 1000);
  const p = (n: number, w = 2) => String(n).padStart(w, "0");
  return `${p(d.getUTCFullYear(), 4)}-${p(d.getUTCMonth() + 1)}-${p(d.getUTCDate())}T${p(d.getUTCHours())}:${p(d.getUTCMinutes())}:${p(d.getUTCSeconds())}Z`;
}

/** `2026-09-26`. */
export function date(seconds: number): string {
  return iso8601(seconds).slice(0, 10);
}

/** Parses `2026-09-26T10:36:28Z`, with or without fractional seconds or an offset. */
export function parseIso8601(text: string): number | null {
  const m = /^\s*(\d{4})-(\d{2})-(\d{2})T(\d{2}):(\d{2}):(\d{2})/.exec(text);
  if (m === null) return null;
  const secs = Date.UTC(Number(m[1]), Number(m[2]) - 1, Number(m[3]), Number(m[4]), Number(m[5]), Number(m[6])) / 1000;
  return secs < 0 ? null : secs;
}
