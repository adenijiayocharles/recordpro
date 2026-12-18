import type { Schema, SchemaInfo } from "@/lib/api";

/** The schema unqualified names resolve to: the database itself (MySQL), then public, then main. */
export function defaultSchema(schema: Schema): SchemaInfo | undefined {
  const by = (n: string) => schema.schemas.find((s) => s.name === n);
  return by(schema.database) ?? by("public") ?? by("main") ?? schema.schemas[0];
}
