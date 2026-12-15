import type { Change, Driver } from "./api";

export const TYPE_SUGGESTIONS: Record<Driver, string[]> = {
  postgres: ["timestamptz", "text", "varchar(255)", "bigint", "integer", "numeric(10,2)", "boolean", "uuid", "jsonb"],
  mysql: ["varchar(255)", "text", "int", "bigint", "decimal(10,2)", "datetime", "timestamp", "tinyint(1)", "json"],
  sqlite: ["text", "integer", "real", "numeric", "blob"],
};

export const INDEX_METHODS: Record<Driver, string[]> = {
  postgres: ["btree", "hash", "gin", "gist", "brin"],
  mysql: ["btree", "hash"],
  sqlite: ["btree"],
};

export function defaultIndexName(table: string, columns: string[]): string {
  return columns.length ? `${table}_${columns.join("_")}_idx` : "";
}

/** Names the table will have once these changes are applied, in order. */
export function columnsAfter(existing: string[], changes: Change[]): string[] {
  return [...existing, ...changes.flatMap((c) => (c.kind === "add_column" ? [c.name] : []))];
}

export function summarize(change: Change): string {
  return change.kind === "add_column" ? `Add column ${change.name} ${change.data_type}` : `Add ${change.unique ? "unique " : ""}index ${change.name} on (${change.columns.join(", ")})`;
}
