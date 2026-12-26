import type { Cell, ColumnInfo } from "@/lib/api";
import { binaryText, isBinary, isInfinite } from "@/lib/grid/binary";
import { convertZone, cutText, formatBinary, formatBool, formatDateTime, formatNumber } from "@/lib/grid/format";
import type { Kind } from "@/lib/grid/columnKind";
import type { Settings } from "@/lib/app/settings";

/** The text a cell shows. Only display changes: edits, exports and the tooltip use the real value. */
export function cellText(value: Cell, kind: Kind, info: ColumnInfo, s: Settings): string {
  if (/bool/i.test(info.data_type) || typeof value === "boolean") {
    const b = formatBool(value, s.boolAs);
    if (b !== null) return b;
  }
  if (isBinary(value)) {
    const shown = value.$hex === undefined ? binaryText(value) : formatBinary(`\\x${value.$hex}`, s.binaryAs);
    return cutText(shown, s.cutoff);
  }
  if (isInfinite(value)) return value.$real;
  let text = String(value);
  if (typeof value === "string" && /bytea/i.test(info.data_type)) text = formatBinary(value, s.binaryAs);
  else if (kind === "time" && typeof value === "string") text = formatDateTime(convertZone(value, s.timeZone), s.dateFormat, s.timeFormat);
  else if ((kind === "int" || kind === "money") && s.numberFormat !== "raw" || s.decimals >= 0 && kind === "money") {
    if (kind === "int") text = formatNumber(value as string | number, s.numberFormat, -1);
    else if (kind === "money") {
      // Money keeps at least two decimals unless a number of places is chosen.
      const frac = /\.(\d+)$/.exec(String(value))?.[1].length ?? 0;
      text = formatNumber(value as string | number, s.numberFormat, s.decimals >= 0 ? s.decimals : frac < 2 ? 2 : -1);
    }
  }
  return cutText(text, s.cutoff);
}

export function cellColor(kind: Kind, info: ColumnInfo): string {
  if (kind === "int") return "var(--k-ff9e64)";
  if (kind === "money") return "var(--text)";
  if (info.primary_key || info.name === "name") return "var(--text)";
  return "var(--text-2)";
}
