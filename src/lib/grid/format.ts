import type { Cell } from "@/lib/api";
import type { Settings } from "@/lib/app/settings";

const PLAIN_NUMBER = /^(-?)(\d+)(?:\.(\d+))?$/;

const SEPARATORS = {
  en: { group: ",", point: "." },
  de: { group: ".", point: "," },
  fr: { group: " ", point: "," },
} as const;

/**
 * Format a number, or text that is one, without ever turning it into a
 * float: a long decimal keeps every digit. Anything else comes back as it was.
 */
export function formatNumber(value: string | number, format: Settings["numberFormat"], decimals: number): string {
  const text = typeof value === "number" ? (Number.isFinite(value) ? String(value) : "") : value.trim();
  const m = PLAIN_NUMBER.exec(text);
  if (!m) return String(value);
  const [, sign, whole, frac = ""] = m;
  let fraction = frac;
  let digits = whole;
  if (decimals >= 0) {
    if (frac.length > decimals) {
      // Round half up on the decimal digits, carrying into the whole part.
      const kept = (whole + frac.slice(0, decimals)).split("").map(Number);
      if (Number(frac[decimals]) >= 5) {
        let i = kept.length - 1;
        while (i >= 0 && kept[i] === 9) kept[i--] = 0;
        if (i < 0) kept.unshift(1);
        else kept[i]++;
      }
      const all = kept.join("");
      digits = all.slice(0, all.length - decimals) || "0";
      fraction = decimals ? all.slice(all.length - decimals) : "";
    } else {
      fraction = frac.padEnd(decimals, "0");
    }
  }
  if (format === "raw") return `${sign}${digits}${fraction ? "." + fraction : ""}`;
  const { group, point } = SEPARATORS[format];
  const grouped = digits.replace(/\B(?=(\d{3})+(?!\d))/g, group);
  return `${sign}${grouped}${fraction ? point + fraction : ""}`;
}

const DATE_TIME = /^(\d{4})-(\d{2})-(\d{2})(?:([ T])(\d{2}):(\d{2})(?::(\d{2}))?(\.\d+)?)?(.*)$/;
const TIME_ONLY = /^(\d{2}):(\d{2})(?::(\d{2}))?(\.\d+)?(.*)$/;

function clock(h: string, m: string, s: string | undefined, frac: string | undefined, hour12: boolean): string {
  const sec = s !== undefined ? `:${s}${frac ?? ""}` : "";
  if (!hour12) return `${h}:${m}${sec}`;
  const n = Number(h);
  return `${n % 12 === 0 ? 12 : n % 12}:${m}${sec} ${n < 12 ? "AM" : "PM"}`;
}

/** Re-order the parts of a date and time as text. A zone suffix such as +02 or Z is kept as it was; nothing is converted. */
export function formatDateTime(text: string, date: Settings["dateFormat"], time: Settings["timeFormat"]): string {
  const dt = DATE_TIME.exec(text);
  if (dt) {
    const [, y, mo, d, , h, mi, s, frac, rest] = dt;
    if (Number(mo) < 1 || Number(mo) > 12 || Number(d) < 1 || Number(d) > 31) return text;
    const day = date === "dmy" ? `${d}/${mo}/${y}` : date === "mdy" ? `${mo}/${d}/${y}` : `${y}-${mo}-${d}`;
    if (h === undefined) return day + rest;
    if (Number(h) > 23 || Number(mi) > 59) return text;
    return `${day} ${clock(h, mi, s, frac, time === "12")}${rest}`;
  }
  const t = TIME_ONLY.exec(text);
  if (t && Number(t[1]) <= 23 && Number(t[2]) <= 59) return clock(t[1], t[2], t[3], t[4], time === "12") + t[5];
  return text;
}

const WITH_OFFSET = /^(\d{4})-(\d{2})-(\d{2})[ T](\d{2}):(\d{2})(?::(\d{2}))?(\.\d+)?(Z|[+-]\d{2}(?::?\d{2})?)$/;
const two = (n: number) => String(n).padStart(2, "0");

/** The zone suffix for an offset in minutes: "Z" for UTC, else "+02" or "+05:30". */
function suffix(minutes: number, utc: boolean): string {
  if (utc) return "+00";
  const sign = minutes >= 0 ? "+" : "-";
  const a = Math.abs(minutes);
  return `${sign}${two(Math.floor(a / 60))}${a % 60 ? ":" + two(a % 60) : ""}`;
}

/**
 * Show a timestamp that carries its own offset (such as timestamptz) in UTC or
 * in this computer's zone. Text with no offset has no known zone, so it is left
 * exactly as it was; nothing is guessed.
 */
export function convertZone(text: string, to: "database" | "local" | "utc", localOffset?: (at: Date) => number): string {
  if (to === "database") return text;
  const m = WITH_OFFSET.exec(text);
  if (!m) return text;
  const [, y, mo, d, h, mi, s = "00", frac = "", zone] = m;
  let off = 0;
  if (zone !== "Z") {
    const digits = zone.slice(1).replace(":", "");
    off = (zone[0] === "-" ? -1 : 1) * (Number(digits.slice(0, 2)) * 60 + Number(digits.slice(2) || "0"));
  }
  const instant = Date.UTC(Number(y), Number(mo) - 1, Number(d), Number(h), Number(mi), Number(s)) - off * 60000;
  if (!Number.isFinite(instant)) return text;
  const at = new Date(instant);
  const minutes = to === "utc" ? 0 : -(localOffset ? localOffset(at) : at.getTimezoneOffset());
  const shown = new Date(instant + minutes * 60000);
  const date = `${shown.getUTCFullYear()}-${two(shown.getUTCMonth() + 1)}-${two(shown.getUTCDate())}`;
  const time = `${two(shown.getUTCHours())}:${two(shown.getUTCMinutes())}:${two(shown.getUTCSeconds())}`;
  return `${date} ${time}${frac}${suffix(minutes, to === "utc")}`;
}

/**
 * PostgreSQL sends bytea as `\x0a1b…`. Show it as hex, base64 or just its size.
 * Anything that is not that form (MySQL and SQLite send only "<binary N bytes>") comes back unchanged.
 */
export function formatBinary(text: string, as: "hex" | "base64" | "size"): string {
  const m = /^\\x([0-9a-fA-F]*)$/.exec(text);
  if (!m || m[1].length % 2) return text;
  const hex = m[1];
  const n = hex.length / 2;
  if (as === "hex") return text;
  if (as === "size") return `<binary ${n} byte${n === 1 ? "" : "s"}>`;
  const bytes = new Uint8Array(n);
  for (let i = 0; i < n; i++) bytes[i] = parseInt(hex.slice(i * 2, i * 2 + 2), 16);
  let bin = "";
  for (const b of bytes) bin += String.fromCharCode(b);
  return btoa(bin);
}

/** How a true/false value is drawn. Anything that is not clearly a boolean comes back unchanged. */
export function formatBool(value: Cell, as: Settings["boolAs"]): string | null {
  let b: boolean | null = null;
  if (typeof value === "boolean") b = value;
  else if (typeof value === "string") {
    const v = value.toLowerCase();
    if (v === "true" || v === "t") b = true;
    else if (v === "false" || v === "f") b = false;
  } else if (value === 1 || value === 0) b = value === 1;
  if (b === null) return null;
  if (as === "mark") return b ? "✓" : "✗";
  if (as === "bit") return b ? "1" : "0";
  return b ? "true" : "false";
}

/** Cut a long value for display; the full text stays in the tooltip. */
export function cutText(text: string, max: number): string {
  const chars = Array.from(text);
  return chars.length <= max ? text : chars.slice(0, max).join("") + "…";
}

/** A count with thousands separators, the same way everywhere ("12,345"). */
export function formatCount(n: number): string {
  return n.toLocaleString("en-US");
}
