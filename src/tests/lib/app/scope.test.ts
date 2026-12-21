import { describe, expect, it } from "vitest";
import { scopeOf } from "@/lib/app/scope";
import type { Conn, Tab } from "@/lib/types";

const conn = (driver: string, database = "shop"): Conn => ({ id: "c1", config: { driver }, schema: { database, schemas: [] } }) as unknown as Conn;
const table = (schema: string): Tab => ({ key: "k", kind: "table", connId: "c1", schema, table: "t", title: "t", view: "data" });

describe("scopeOf", () => {
  it("names the database, and the schema for PostgreSQL", () => {
    expect(scopeOf(conn("postgres"), table("sales"))).toBe("shop · sales · t");
    expect(scopeOf(conn("postgres"), null)).toBe("shop");
    expect(scopeOf(conn("postgres"), table("shop"))).toBe("shop · t");
  });
  it("uses the open table's schema as MySQL's database, even when the data source names none", () => {
    expect(scopeOf(conn("mysql"), table("shop"))).toBe("shop · t");
    expect(scopeOf(conn("mysql", ""), table("avionexus_new"))).toBe("avionexus_new · t");
    expect(scopeOf(conn("mysql", ""), null)).toBeNull();
  });
  it("names only the table for a SQLite file, and nothing without a connection", () => {
    expect(scopeOf(conn("sqlite", "main"), table("main"))).toBe("t");
    expect(scopeOf(conn("sqlite", "main"), null)).toBeNull();
    expect(scopeOf(null, null)).toBeNull();
  });
  it("follows the collection and key database", () => {
    const m: Tab = { key: "k", kind: "collection", connId: "c1", database: "app", collection: "users", title: "users" };
    expect(scopeOf(conn("mongodb"), m)).toBe("app · users");
    expect(scopeOf(conn("redis"), { key: "k", kind: "redis", connId: "c1", db: 3, pattern: "*", title: "x" })).toBe("db3");
    expect(scopeOf(conn("redis"), null)).toBeNull();
  });
  it("ignores a tab from another data source", () => {
    expect(scopeOf(conn("postgres"), { ...(table("sales") as Extract<Tab, { kind: "table" }>), connId: "other" })).toBe("shop");
  });
});
