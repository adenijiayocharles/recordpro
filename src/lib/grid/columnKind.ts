import type { Cell } from "@/lib/api";

export type Kind = "int" | "money" | "text" | "enum" | "email" | "geo" | "time";

/** Icon path and colour per column kind, from the design's Table data screen. */
export const KINDS: Record<Kind, { path: string; color: string; label: string; right: boolean; width: number }> = {
  int: { path: "M5 9h14M5 15h14M10 4 8 20M16 4l-2 16", color: "var(--k-ff9e64)", label: "Integer", right: true, width: 80 },
  money: { path: "M12 2v20M17 5H9.5a3.5 3.5 0 0 0 0 7h5a3.5 3.5 0 0 1 0 7H6", color: "var(--k-9ece6a)", label: "Decimal amount", right: true, width: 106 },
  text: { path: "M4 7V5h16v2M9 19h6M12 5v14", color: "var(--k-c4c9d2)", label: "Text", right: false, width: 188 },
  enum: { path: "M8 6h13M8 12h13M8 18h13M3 6h.01M3 12h.01M3 18h.01", color: "var(--k-bb9af7)", label: "Set of values", right: false, width: 110 },
  email: { path: "M16 12a4 4 0 1 1-8 0 4 4 0 0 1 8 0zM16 12v1.5a2.5 2.5 0 0 0 5 0V12a9 9 0 1 0-3.5 7.1", color: "var(--k-7dcfff)", label: "Email", right: false, width: 220 },
  geo: { path: "M12 3a9 9 0 1 0 0 18 9 9 0 0 0 0-18zM3 12h18M12 3a14 14 0 0 1 0 18M12 3a14 14 0 0 0 0 18", color: "var(--k-7dcfff)", label: "Country code", right: false, width: 94 },
  time: { path: "M12 3a9 9 0 1 0 0 18 9 9 0 0 0 0-18zM12 7v5l3 2", color: "var(--k-e0af68)", label: "Date and time", right: false, width: 128 },
};

/**
 * Pick a kind from the declared type, then from the column name for text
 * columns. SQLite has no real types, so declared types follow its own affinity
 * rules: anything containing "INT" is an integer.
 */
export function kindOf(name: string, declaredType: string): Kind {
  const type = declaredType.toLowerCase();
  const col = name.toLowerCase();
  if (/timestamp|date|time/.test(type)) return "time";
  if (/int/.test(type)) return "int";
  if (/numeric|decimal|money|real|floa|doub/.test(type)) return "money";
  if (/email/.test(col)) return "email";
  if (/^(country|country_code)$/.test(col)) return "geo";
  if (/^(status|plan|method)$/.test(col)) return "enum";
  return "text";
}

export function columnWidth(name: string, kind: Kind): number {
  return Math.max(KINDS[kind].width, name.length * 8 + 56);
}

export function formatCell(value: Cell, kind: Kind): string {
  if (typeof value === "number" && kind === "money") {
    return value.toLocaleString("en-US", { minimumFractionDigits: 2, maximumFractionDigits: 6 });
  }
  return String(value);
}

/** "email · varchar(255) · not null", shown in the status bar. */
export function describeColumn(c: { name: string; data_type: string; not_null: boolean; primary_key: boolean }): string {
  const parts = [c.name, c.data_type || "any type"];
  if (c.primary_key) parts.push("primary key");
  if (c.not_null) parts.push("not null");
  return parts.join(" · ");
}

export const MIN_COLUMN_WIDTH = 48;
