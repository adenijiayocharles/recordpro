import type { Driver } from "./api";

/** Splitting editor text into statements, so ⌘↵ runs the one under the caret. */

export interface Span {
  from: number;
  to: number;
}

/**
 * Split on semicolons that are not inside a string, quoted name, comment or
 * dollar-quoted block. Spans exclude the semicolon and surrounding blank space.
 * Statements that hold only comments are dropped.
 */
export function splitStatements(sql: string): Span[] {
  const spans: Span[] = [];
  let start = 0;
  let i = 0;
  let real = false; // saw anything besides whitespace and comments
  const n = sql.length;

  const push = (end: number) => {
    if (real) {
      let from = start;
      let to = end;
      while (from < to && /\s/.test(sql[from])) from++;
      while (to > from && /\s/.test(sql[to - 1])) to--;
      if (to > from) spans.push({ from, to });
    }
    real = false;
  };

  while (i < n) {
    const c = sql[i];
    const next = sql[i + 1];
    if (c === "-" && next === "-") {
      while (i < n && sql[i] !== "\n") i++;
    } else if (c === "/" && next === "*") {
      const end = sql.indexOf("*/", i + 2);
      i = end < 0 ? n : end + 2;
    } else if (c === "'" || c === '"' || c === "`") {
      real = true;
      i++;
      while (i < n) {
        if (sql[i] === "\\" && c === "'") {
          i += 2;
        } else if (sql[i] === c) {
          if (sql[i + 1] === c) i += 2;
          else break;
        } else i++;
      }
      i++;
    } else if (c === "$") {
      const m = /^\$([A-Za-z_][A-Za-z0-9_]*)?\$/.exec(sql.slice(i));
      real = true;
      if (m) {
        const end = sql.indexOf(m[0], i + m[0].length);
        i = end < 0 ? n : end + m[0].length;
      } else i++;
    } else if (c === ";") {
      push(i);
      i++;
      start = i;
    } else {
      if (!/\s/.test(c)) real = true;
      i++;
    }
  }
  push(n);
  return spans;
}

/**
 * The statement to run for a caret position: the one containing it, else the
 * nearest one before it (the caret often sits just after the semicolon), else
 * the first one after it.
 */
export function statementAt(sql: string, pos: number): Span | null {
  const spans = splitStatements(sql);
  if (spans.length === 0) return null;
  const inside = spans.find((s) => pos >= s.from && pos <= s.to);
  if (inside) return inside;
  const before = [...spans].reverse().find((s) => s.to < pos);
  return before ?? spans[0];
}

// ---- generating SQL for menu actions ----

export function quoteIdent(driver: Driver, name: string): string {
  return driver === "mysql" ? `\`${name.replace(/`/g, "``")}\`` : `"${name.replace(/"/g, '""')}"`;
}

/** SQLite has one schema, so its tables are named bare; the others are qualified. */
export function qualifiedName(driver: Driver, schema: string, table: string): string {
  return driver === "sqlite" ? quoteIdent(driver, table) : `${quoteIdent(driver, schema)}.${quoteIdent(driver, table)}`;
}

export function selectTop(driver: Driver, schema: string, table: string, rows = 100): string {
  return `SELECT *\nFROM ${qualifiedName(driver, schema, table)}\nLIMIT ${rows};`;
}

export function selectDistinct(driver: Driver, schema: string, table: string, column: string, rows = 500): string {
  const col = quoteIdent(driver, column);
  return `SELECT DISTINCT ${col}\nFROM ${qualifiedName(driver, schema, table)}\nORDER BY ${col}\nLIMIT ${rows};`;
}
