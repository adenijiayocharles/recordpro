/** Which native picker suits a column's declared type, or null when it has none. */
export type PickerKind = "date" | "datetime" | "time";

export function pickerKind(dataType: string): PickerKind | null {
  const t = dataType.toLowerCase().trim();
  if (/timestamp|datetime/.test(t)) return "datetime";
  if (/^date\b/.test(t)) return "date";
  if (/^time\b/.test(t)) return "time";
  return null;
}

const withSeconds = (t: string) => (t.length === 5 ? `${t}:00` : t);

/**
 * The stored text in the form the browser's picker wants, "" for no value, or
 * null when the text is not a date the picker can show (the cell then stays a text box).
 */
export function toPickerValue(text: string, kind: PickerKind): string | null {
  const s = text.trim();
  if (s === "") return "";
  if (kind === "date") return /^\d{4}-\d{2}-\d{2}(?:[T ]|$)/.test(s) ? s.slice(0, 10) : null;
  if (kind === "time") {
    const m = /^(\d{2}:\d{2}(?::\d{2})?)(?:\.\d+)?(?:Z|[+-]\d{2}(?::?\d{2})?)?$/.exec(s);
    return m ? withSeconds(m[1]) : null;
  }
  const m = /^(\d{4}-\d{2}-\d{2})[T ](\d{2}:\d{2}(?::\d{2})?)/.exec(s);
  return m ? `${m[1]}T${withSeconds(m[2])}` : null;
}

/**
 * What to store after the picker returns `picked`. A value that matches the
 * original is returned as the original, so fractions and time zones are never
 * lost by opening the picker; a changed value keeps the original's zone suffix.
 */
export function fromPickerValue(picked: string, kind: PickerKind, original: string): string {
  if (picked === "") return "";
  if (toPickerValue(original, kind) === picked) return original;
  if (kind === "date") return picked;
  const zone = /(Z|[+-]\d{2}(?::?\d{2})?)$/.exec(original.trim().replace(/^\d{4}-\d{2}-\d{2}/, ""));
  const base = kind === "datetime" ? picked.replace("T", " ") : picked;
  return zone ? base + zone[1] : base;
}

const pad = (n: number) => String(n).padStart(2, "0");
export const dateText = (y: number, m: number, d: number) => `${y}-${pad(m + 1)}-${pad(d)}`;

/** Six weeks (Sunday first) that cover month `m` (0-11) of year `y`; days outside it are flagged. */
export function monthGrid(y: number, m: number): { y: number; m: number; d: number; inMonth: boolean; text: string }[] {
  const first = new Date(Date.UTC(y, m, 1));
  const start = Date.UTC(y, m, 1 - first.getUTCDay());
  return Array.from({ length: 42 }, (_, i) => {
    const day = new Date(start + i * 86_400_000);
    const dy = day.getUTCFullYear();
    const dm = day.getUTCMonth();
    const dd = day.getUTCDate();
    return { y: dy, m: dm, d: dd, inMonth: dm === m && dy === y, text: dateText(dy, dm, dd) };
  });
}

/** Split a picker value ("2024-03-05T10:20:30", "2024-03-05" or "10:20:30") into its parts. */
export function splitPicked(v: string): { date: string; time: string } {
  const m = /^(?:(\d{4}-\d{2}-\d{2}))?(?:T)?(\d{2}:\d{2}:\d{2})?$/.exec(v);
  return { date: m?.[1] ?? "", time: m?.[2] ?? "00:00:00" };
}
