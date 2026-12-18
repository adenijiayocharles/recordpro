import type { ColumnInfo, DateFormat, FileInfo } from "@/lib/api";

/** `Country Code`, `country_code` and `COUNTRY-CODE` are the same name. */
export const normalize = (name: string): string => name.toLowerCase().replace(/[^a-z0-9]/g, "");

export interface Row {
  /** Position in the file. */
  index: number;
  header: string;
  /** Table column, or `null` to skip. */
  column: string | null;
  cleanNumber: boolean;
  dateFormat: DateFormat | null;
}

const NUMERIC = /int|numeric|decimal|float|double|real|money|number/i;
const TEMPORAL = /date|time/i;

/** Match file columns to table columns by name, and pre-tick the clean-up the sample values suggest. */
export function autoMatch(info: FileInfo, columns: ColumnInfo[]): Row[] {
  const used = new Set<string>();
  return info.headers.map((header, index) => {
    const found = columns.find((c) => !used.has(c.name) && normalize(c.name) === normalize(header));
    if (found) used.add(found.name);
    const g = info.guesses[index];
    return {
      index,
      header,
      column: found?.name ?? null,
      cleanNumber: !!found && !!g?.needs_number_cleanup && NUMERIC.test(found.data_type),
      dateFormat: found && g?.date_format && TEMPORAL.test(found.data_type) ? g.date_format : null,
    };
  });
}

/** What the Status column says about a row. */
export function statusOf(row: Row, columns: ColumnInfo[]): { text: string; tone: "ok" | "note" | "skip" | "warn" } {
  if (row.column === null) return { text: "skipped", tone: "skip" };
  if (row.cleanNumber) return { text: "strip currency and separators", tone: "note" };
  if (row.dateFormat) return { text: row.dateFormat === "dmy" ? "DD/MM/YYYY" : "MM/DD/YYYY", tone: "note" };
  const col = columns.find((c) => c.name === row.column);
  return col ? { text: "ok", tone: "ok" } : { text: "no such column", tone: "warn" };
}
