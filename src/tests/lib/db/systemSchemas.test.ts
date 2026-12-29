import { describe, expect, it } from "vitest";
import type { Schema, SchemaInfo } from "@/lib/api";
import { keepSystemTables, originOf, withSchema } from "@/lib/db/systemSchemas";

const db = (name: string, ...tables: string[]): SchemaInfo => ({ name, tables: tables.map((t) => ({ name: t, kind: "table", columns: [] })) });
const schema = (...schemas: SchemaInfo[]): Schema => ({ version: "8", database: "", schemas });

describe("MySQL system databases read on demand", () => {
  it("puts one that was read in the place of its name", () => {
    const own = db("mysql");
    const first = schema(db("shop", "orders"), own);
    const next = withSchema(first, own, db("mysql", "user"));
    expect(next.schemas[1].tables.map((t) => t.name)).toEqual(["user"]);
    expect(next.schemas[0]).toBe(first.schemas[0]);
    // Still the same load, however many are read into it.
    expect(originOf(next)).toBe(first);
    expect(originOf(withSchema(next, next.schemas[1], db("mysql")))).toBe(first);
  });

  it("ignores an answer for a schema that has been loaded again since", () => {
    const now = schema(db("mysql"));
    expect(withSchema(now, db("mysql"), db("mysql", "user"))).toBe(now);
  });

  it("keeps what was read across a refresh, so an open tab stays", () => {
    const old = schema(db("shop", "orders"), db("mysql", "user"), db("sys"));
    const fresh = schema(db("shop"), db("mysql"), db("sys"));
    const next = keepSystemTables("mysql", old, fresh);
    expect(next.schemas.map((s) => s.tables.length)).toEqual([0, 1, 0]);
    expect(keepSystemTables("postgres", old, fresh)).toBe(fresh);
  });
});
