import type { Conn, Tab } from "@/lib/types";

/**
 * Where the open tab works inside its data source, for the status bar:
 * the database (and the schema too where a database has several, PostgreSQL),
 * then the table or collection. Null when the data source's own name already
 * says it (a SQLite file) or the tab has no place.
 *
 * MySQL's data source may not name a database at all, so the open table's
 * schema, which is the database, is the answer there.
 */
export function scopeOf(conn: Conn | null, tab: Tab | null | undefined): string | null {
  if (!conn) return null;
  const driver = conn.config.driver;
  const own = tab && "connId" in tab && tab.connId === conn.id ? tab : null;
  let parts: (string | null | undefined)[];
  switch (driver) {
    case "sqlite":
      parts = [own?.kind === "table" ? own.table : null];
      break;
    case "mongodb":
      parts = own?.kind === "collection" ? [own.database, own.collection] : [];
      break;
    case "redis":
      parts = [own?.kind === "redis" ? `db${own.db}` : null];
      break;
    case "mysql":
      parts = [(own?.kind === "table" || own?.kind === "diagram" ? own.schema : null) || conn.schema.database, own?.kind === "table" ? own.table : null];
      break;
    default: {
      const database = conn.schema.database;
      const schema = own?.kind === "table" || own?.kind === "diagram" ? own.schema : null;
      parts = [database, schema && schema !== database ? schema : null, own?.kind === "table" ? own.table : null];
    }
  }
  const text = parts.filter(Boolean).join(" · ");
  return text || null;
}
