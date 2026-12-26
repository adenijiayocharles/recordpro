import type { Cell, ColumnDetail, ColumnInfo, Driver } from "@/lib/api";
import { binaryText, isBinary, isInfinite, plainText } from "@/lib/grid/binary";
import { isNumericColumn, literalFor } from "@/lib/db/quickFilter";
import { quoteIdent } from "@/lib/db/sql";

/** Some columns of some rows, as the grid shows them. */
export interface Block {
  columns: ColumnInfo[];
  rows: Cell[][];
}

const PLAIN_NUMBER = /^[-+]?\d+(\.\d+)?([eE][-+]?\d+)?$/;

/** A spreadsheet runs text that starts with these as a formula, so such text gets a leading quote. */
function guardFormula(text: string): string {
  return /^[=+\-@\t\r]/.test(text) && !PLAIN_NUMBER.test(text) && text !== "-Infinity" ? `'${text}` : text;
}

const text = (c: Cell): string => (c === null ? "" : plainText(c));

function tsvField(c: Cell): string {
  const t = guardFormula(text(c));
  return /[\t\r\n"]/.test(t) ? `"${t.replace(/"/g, '""')}"` : t;
}

/** Tab-separated with a header row, in the shape Excel and Numbers paste into cells. */
export function toTsv({ columns, rows }: Block): string {
  return [columns.map((c) => tsvField(c.name)).join("\t"), ...rows.map((r) => r.map(tsvField).join("\t"))].join("\n");
}

function jsonValue(c: ColumnInfo, v: Cell): unknown {
  if (v === null) return null;
  if (isBinary(v)) return binaryText(v);
  if (isInfinite(v)) return v.$real;
  if (typeof v !== "string") return v;
  // Only what survives the trip back to the same text becomes a number.
  if (isNumericColumn(c) && PLAIN_NUMBER.test(v) && String(Number(v)) === v) return Number(v);
  if (/bool/i.test(c.data_type) && /^(true|false)$/i.test(v)) return v.toLowerCase() === "true";
  return v;
}

/** An array of objects, one per row. */
export function toJson({ columns, rows }: Block): string {
  return JSON.stringify(rows.map((r) => Object.fromEntries(columns.map((c, i) => [c.name, jsonValue(c, r[i])]))), null, 2);
}

const mdField = (c: Cell) => (c === null ? "NULL" : plainText(c).replace(/\|/g, "\\|").replace(/\r?\n/g, "<br>"));

export function toMarkdown({ columns, rows }: Block): string {
  const line = (cells: string[]) => `| ${cells.join(" | ")} |`;
  return [line(columns.map((c) => mdField(c.name))), line(columns.map(() => "---")), ...rows.map((r) => line(r.map(mdField)))].join("\n");
}

/** One INSERT per row. `table` is already quoted, as in `"public"."orders"`. `filled` says which columns the database fills in. */
export function toInsertSql(driver: Driver, table: string, { columns, rows }: Block, filled: Pick<ColumnDetail, "name" | "generated">[] = []): string {
  const how = (name: string) => filled.find((f) => f.name === name)?.generated;
  // Generated columns cannot be written to.
  const written = columns.map((c, i) => ({ c, i })).filter(({ c }) => how(c.name) !== "generated");
  const names = written.map(({ c }) => quoteIdent(driver, c.name)).join(", ");
  const override = driver === "postgres" && written.some(({ c }) => how(c.name) === "identity") ? " OVERRIDING SYSTEM VALUE" : "";
  return rows.map((r) => `INSERT INTO ${table} (${names})${override} VALUES (${written.map(({ c, i }) => literalFor(driver, c, r[i])).join(", ")});`).join("\n");
}

/** `('a', 'b', 3)` for an IN condition. NULLs are left out, since IN never matches them. */
export function toInList(driver: Driver, column: ColumnInfo, values: Cell[]): string {
  const items = values.filter((v) => v !== null).map((v) => literalFor(driver, column, v));
  return `(${items.length ? items.join(", ") : "NULL"})`;
}

/** The text of one pasted block: rows by lines, cells by tabs. A trailing line break adds no row. */
export function parseGrid(clip: string): string[][] {
  const lines = clip.replace(/\r\n?/g, "\n").split("\n");
  if (lines.length > 1 && lines[lines.length - 1] === "") lines.pop();
  return lines.map((l) => l.split("\t"));
}

