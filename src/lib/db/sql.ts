import type { Driver } from "@/lib/api";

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

/**
 * A string as an SQL literal. MySQL always reads a backslash as an escape, and PostgreSQL
 * does when `standard_conforming_strings` is off, so a backslash is doubled there. PostgreSQL
 * text with one is written `E'...'`, which reads it as an escape under either setting (the
 * same rule the backend uses for row edits). SQLite has no backslash escapes.
 */
export function sqlString(driver: Driver, text: string): string {
  const body = text.replace(/'/g, "''");
  if (driver === "sqlite" || !text.includes("\\")) return `'${body}'`;
  const doubled = body.replace(/\\/g, "\\\\");
  return driver === "postgres" ? `E'${doubled}'` : `'${doubled}'`;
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

/** Words that Rust (`destructive_startup_word`) refuses in "Session setup SQL"; this mirror only lets the dialog say so before it asks anything else. */
const STARTUP_REFUSED = /\b(delete|drop|truncate|update|alter|rename|grant|revoke)\b/i;

function withoutQuotedText(sql: string): string {
  return sql.replace(/'(?:[^']|'')*'|"(?:[^"]|"")*"|`[^`]*`|--[^\n]*|#[^\n]*/g, " ");
}

/** Does this startup script hold a statement the backend refuses? */
export function hasRefusedStartupWord(sql: string): boolean {
  return STARTUP_REFUSED.test(withoutQuotedText(sql));
}

/**
 * Tables named without a database or schema in front (`FROM orders`, not
 * `FROM shop.orders`), in the order they appear. Table functions and
 * subqueries are skipped.
 */
export function unqualifiedTables(sql: string): string[] {
  const clean = withoutQuotedText(sql.replace(/\/\*[\s\S]*?\*\//g, " "));
  const out: string[] = [];
  const re = /\b(?:from|join|into)\s+([A-Za-z_][\w$]*)(?![\w$]|\s*[.(])/gi;
  for (const m of clean.matchAll(re)) out.push(m[1]);
  return out;
}
