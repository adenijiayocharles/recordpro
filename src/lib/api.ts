import { invoke } from "@tauri-apps/api/core";

export interface ColumnInfo {
  name: string;
  data_type: string;
  not_null: boolean;
  primary_key: boolean;
  foreign_key: boolean;
}

export interface TableInfo {
  name: string;
  kind: "table" | "view";
  columns: ColumnInfo[];
}

export interface Schema {
  version: string;
  tables: TableInfo[];
}

export interface Opened {
  id: string;
  schema: Schema;
}

export type Cell = string | number | boolean | null;

export interface Page {
  rows: Cell[][];
  total: number;
}

export type SortDir = "asc" | "desc";

export interface Sort {
  column: string;
  dir: SortDir;
}

/** Commands reject with a plain string. */
export function errorMessage(e: unknown): string {
  if (typeof e === "string") return e;
  if (e instanceof Error) return e.message;
  return "Something went wrong";
}

export const api = {
  testSqlite: (path: string) =>
    invoke<{ version: string; millis: number }>("test_sqlite", { path }),
  connectSqlite: (path: string) => invoke<Opened>("connect_sqlite", { path }),
  openSample: () => invoke<Opened>("open_sample"),
  disconnect: (id: string) => invoke<void>("disconnect", { id }),
  getSchema: (id: string) => invoke<Schema>("get_schema", { id }),
  tablePage: (id: string, table: string, sort: Sort | null, offset: number, limit: number) =>
    invoke<Page>("table_page", { id, table, sort, offset, limit }),
};
