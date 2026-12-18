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
