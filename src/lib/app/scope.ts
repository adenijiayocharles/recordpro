import type { Conn, Tab } from "@/lib/types";

/**
 * Where the open tab is working inside its data source, for the status bar:
 * the database, and the schema too where a database has several (PostgreSQL).
 * Null when the data source's own name already says it (a SQLite file) or the tab has no place.
 */
export function scopeOf(conn: Conn | null, tab: Tab | null | undefined): string | null {
  if (!conn) return null;
  const driver = conn.config.driver;
  if (driver === "sqlite") return null;
  if (driver === "mongodb") return tab?.kind === "collection" && tab.connId === conn.id ? tab.database : null;
  if (driver === "redis") return tab?.kind === "redis" && tab.connId === conn.id ? `db${tab.db}` : null;
  const database = conn.schema.database;
  const schema = (tab?.kind === "table" || tab?.kind === "diagram") && tab.connId === conn.id ? tab.schema : null;
  // MySQL's schema is the database itself.
  if (driver === "postgres" && schema && schema !== database) return `${database} · ${schema}`;
  return database || null;
}
