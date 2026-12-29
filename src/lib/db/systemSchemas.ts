import type { Driver, Schema, SchemaInfo } from "@/lib/api";

/** MySQL and MariaDB's own databases. The backend keeps the same list. */
const MYSQL = ["information_schema", "mysql", "performance_schema", "sys"];

export const isSystemSchema = (driver: Driver, name: string) => driver === "mysql" && MYSQL.includes(name.toLowerCase());

export const SYSTEM_SCHEMA_HINT = "This is one of the server's own databases";

/** The schema as first loaded: system databases read later do not make it another load. */
export const originOf = (schema: Schema): Schema => schema.origin ?? schema;

/** The schema with the database `placeholder` stands for filled in. */
export function withSchema(schema: Schema, placeholder: SchemaInfo, read: SchemaInfo): Schema {
  if (!schema.schemas.includes(placeholder)) return schema;
  return { ...schema, origin: originOf(schema), schemas: schema.schemas.map((s) => (s === placeholder ? read : s)) };
}

/** A refresh lists system databases by name again; what was read is kept, or an open tab would lose its table. */
export function keepSystemTables(driver: Driver, old: Schema, fresh: Schema): Schema {
  const read = (s: SchemaInfo) => (s.tables.length === 0 && isSystemSchema(driver, s.name) ? old.schemas.find((o) => o.name === s.name && o.tables.length > 0) : undefined);
  if (!fresh.schemas.some(read)) return fresh;
  return { ...fresh, schemas: fresh.schemas.map((s) => read(s) ?? s) };
}
