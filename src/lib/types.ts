import type { ConnectionConfig, Schema, RoutineKind } from "@/lib/api";

/** A connected data source. `id` is the handle the Rust side knows it by. */
export interface Conn {
  id: string;
  config: ConnectionConfig;
  /** The sample database is not saved anywhere. */
  sample: boolean;
  version: string;
  schema: Schema;
}

export type ColumnActionName = "index" | "rename" | "drop";
/** A column action picked in the Explorer, waiting for the table's Structure view. `seq` tells two asks apart. */
export interface ColumnRequest {
  action: ColumnActionName;
  column: string;
  seq: number;
}

export type TableViewMode = "data" | "structure" | "ddl";

export type Tab =
  | { key: string; kind: "table"; connId: string; schema: string; table: string; title: string; view: TableViewMode; filter?: { text: string; seq: number }; columnRequest?: ColumnRequest; epoch?: number }
  | { key: string; kind: "diagram"; connId: string; schema: string; focus?: string; title: string }
  | { key: string; kind: "console"; connId: string; title: string; initialSql: string; autoRun?: boolean }
  | { key: string; kind: "compare"; title: string; left?: { connId: string; schema: string; table: string } }
  | { key: string; kind: "collection"; connId: string; database: string; collection: string; title: string }
  | { key: string; kind: "redis"; connId: string; db: number; pattern: string; title: string }
  | { key: string; kind: "routine"; connId: string; schema: string; routineKind: RoutineKind; name: string | null; title: string; run?: number }
  | { key: string; kind: "history"; title: string };

export interface Status {
  rows?: string;
  column?: string;
}

/** "main", "db.internal:5432/shop" or the SQLite file name: shown beside the name. */
export function connDetail(c: ConnectionConfig, sample = false): string {
  if (sample) return "in memory";
  if (c.driver === "sqlite") return (c.file ?? "").split(/[\\/]/).pop() ?? "";
  return `${c.host}:${c.port}${c.database ? "/" + c.database : ""}`;
}

export const DRIVER_LABEL = { sqlite: "SQLite", postgres: "PostgreSQL", mysql: "MySQL", mongodb: "MongoDB", redis: "Redis" } as const;
