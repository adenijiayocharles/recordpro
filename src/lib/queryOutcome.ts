import type { ColumnInfo, QueryError, QueryResult } from "@/lib/api";

/** What the results pane shows: nothing yet, a run in progress, rows or a message, or an error. */
export type Outcome =
  | { kind: "none" }
  | { kind: "running" }
  | { kind: "ok"; result: QueryResult; at: number; sql: string; from: number; skip: number }
  | { kind: "error"; error: QueryError; at: number };

/** `SELECT id, id` has two columns with one name; the grid needs distinct ids. */
export function uniqueColumns(columns: ColumnInfo[]): ColumnInfo[] {
  const seen = new Map<string, number>();
  return columns.map((c) => {
    const n = (seen.get(c.name) ?? 0) + 1;
    seen.set(c.name, n);
    return n === 1 ? c : { ...c, name: `${c.name} (${n})` };
  });
}
