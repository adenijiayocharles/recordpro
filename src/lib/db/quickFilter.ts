import type { Cell, ColumnInfo, Driver } from "@/lib/api";
import { binaryText, isBinary, isInfinite } from "@/lib/grid/binary";
import { KINDS, kindOf } from "@/lib/grid/columnKind";
import { quoteIdent, sqlString } from "@/lib/db/sql";

export type FilterOp = "eq" | "ne" | "gt" | "ge" | "lt" | "le" | "contains" | "null" | "not_null";

const PLAIN_NUMBER = /^-?\d+(\.\d+)?$/;

/** Whether a column holds numbers, so a value can go in without quotes. */
export function isNumericColumn(c: Pick<ColumnInfo, "name" | "data_type">): boolean {
  return KINDS[kindOf(c.name, c.data_type)].right;
}

/** A value as an SQL literal for this column: bare for a plain number in a number column, quoted otherwise. */
export function literalFor(driver: Driver, column: Pick<ColumnInfo, "name" | "data_type">, value: Cell): string {
  if (value === null) return "NULL";
  // Without its bytes a value has no literal; the unquoted size stops the statement from running.
  if (isBinary(value)) return value.$hex === undefined ? binaryText(value) : `X'${value.$hex}'`;
  // Only SQLite returns one, and this is how it writes it.
  if (isInfinite(value)) return value.$real === "Infinity" ? "9e999" : "-9e999";
  const text = String(value);
  return isNumericColumn(column) && PLAIN_NUMBER.test(text) ? text : sqlString(driver, text);
}

const SYMBOL: Record<"eq" | "ne" | "gt" | "ge" | "lt" | "le", string> = { eq: "=", ne: "<>", gt: ">", ge: ">=", lt: "<", le: "<=" };

/** `status = 'paid'` and the like, for the WHERE box. */
export function quickCondition(driver: Driver, column: Pick<ColumnInfo, "name" | "data_type">, op: FilterOp, value: Cell): string {
  const name = quoteIdent(driver, column.name);
  if (op === "null" || (op === "eq" && value === null)) return `${name} IS NULL`;
  if (op === "not_null" || (op === "ne" && value === null)) return `${name} IS NOT NULL`;
  if (op === "contains") {
    // `!` is the escape character because a backslash means different things in each database.
    const text = String(value ?? "").replace(/[!%_]/g, (m) => `!${m}`);
    return `${name} LIKE ${sqlString(driver, `%${text}%`)} ESCAPE '!'`;
  }
  return `${name} ${SYMBOL[op]} ${literalFor(driver, column, value)}`;
}

/** Add a condition to the one already in force. */
export function joinFilter(existing: string, condition: string): string {
  const e = existing.trim();
  return e ? `(${e}) AND ${condition}` : condition;
}
