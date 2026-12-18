import type { Sort } from "@/lib/api";

export type OrderParse = { ok: true; sort: Sort | null } | { ok: false; error: string };

const plain = /^[A-Za-z_][\w$]*$/;

/** How a sort reads in the ORDER BY box: `name`, `"order date" DESC`. */
export function formatOrderBy(sort: Sort | null): string {
  if (!sort) return "";
  const name = plain.test(sort.column) ? sort.column : `"${sort.column.replace(/"/g, '""')}"`;
  return `${name} ${sort.dir.toUpperCase()}`;
}

/**
 * Read what was typed in the ORDER BY box: one column, optionally quoted, then ASC or
 * DESC. The column must be one of the table's own, matched without regard to case.
 */
export function parseOrderBy(text: string, columns: string[]): OrderParse {
  const t = text.trim();
  if (t === "") return { ok: true, sort: null };
  if (t.includes(",")) return { ok: false, error: "Sort on one column at a time" };
  const m = /^(?:"((?:[^"]|"")+)"|`([^`]+)`|([A-Za-z_][\w$]*))(?:\s+(asc|desc))?$/i.exec(t);
  if (!m) return { ok: false, error: "Write a column name, then ASC or DESC" };
  const name = m[1] !== undefined ? m[1].replace(/""/g, '"') : (m[2] ?? m[3]);
  const column = columns.find((c) => c === name) ?? columns.find((c) => c.toLowerCase() === name.toLowerCase());
  if (!column) return { ok: false, error: `No column called ${name}` };
  return { ok: true, sort: { column, dir: m[4]?.toLowerCase() === "desc" ? "desc" : "asc" } };
}
