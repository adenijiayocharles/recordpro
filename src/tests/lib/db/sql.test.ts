import { describe, expect, it } from "vitest";
import { hasRefusedStartupWord, qualifiedName, quoteIdent, selectDistinct, selectTop, splitStatements, statementAt, unqualifiedTables } from "@/lib/db/sql";

const texts = (sql: string) => splitStatements(sql).map((s) => sql.slice(s.from, s.to));

describe("splitStatements", () => {
  it("splits on semicolons and trims", () => {
    expect(texts("SELECT 1;\n\n  SELECT 2 ;")).toEqual(["SELECT 1", "SELECT 2"]);
  });
  it("keeps a final statement without a semicolon", () => {
    expect(texts("SELECT 1; SELECT 2")).toEqual(["SELECT 1", "SELECT 2"]);
  });
  it("ignores semicolons in strings, quoted names and comments", () => {
    expect(texts("SELECT 'a;b', \"c;d\", `e;f`; -- x;y\nSELECT 2 /* ; */")).toEqual([
      "SELECT 'a;b', \"c;d\", `e;f`",
      "-- x;y\nSELECT 2 /* ; */", // a leading comment travels with its statement
    ]);
  });
  it("handles doubled and backslash-escaped quotes", () => {
    expect(texts("SELECT 'it''s;'; SELECT 'a\\';b'")).toEqual(["SELECT 'it''s;'", "SELECT 'a\\';b'"]);
  });
  it("handles dollar quoting", () => {
    expect(texts("DO $$ BEGIN PERFORM 1; END $$; SELECT $tag$a;b$tag$")).toEqual([
      "DO $$ BEGIN PERFORM 1; END $$",
      "SELECT $tag$a;b$tag$",
    ]);
  });
  it("drops comment-only and empty statements", () => {
    expect(texts("-- nothing\n;;  ;/* c */;SELECT 1")).toEqual(["SELECT 1"]);
    expect(texts("")).toEqual([]);
  });
  it("survives unterminated strings and comments", () => {
    expect(texts("SELECT 'oops; SELECT 2")).toEqual(["SELECT 'oops; SELECT 2"]);
    expect(texts("SELECT 1 /* never closed ;")).toEqual(["SELECT 1 /* never closed ;"]);
  });
});

describe("statementAt", () => {
  const sql = "SELECT 1;\nSELECT 2;\n\nSELECT 3";
  const at = (pos: number) => {
    const s = statementAt(sql, pos);
    return s && sql.slice(s.from, s.to);
  };
  it("picks the statement under the caret", () => {
    expect(at(3)).toBe("SELECT 1");
    expect(at(14)).toBe("SELECT 2");
    expect(at(sql.length)).toBe("SELECT 3");
  });
  it("falls back to the previous statement just after a semicolon or in a gap", () => {
    expect(at(9)).toBe("SELECT 1");
    expect(at(20)).toBe("SELECT 2");
  });
  it("is null with nothing to run", () => {
    expect(statementAt("  -- hi", 2)).toBeNull();
  });
});

describe("generated SQL", () => {
  it("quotes names per dialect and doubles embedded quotes", () => {
    expect(quoteIdent("postgres", 'a"b')).toBe('"a""b"');
    expect(quoteIdent("mysql", "a`b")).toBe("`a``b`");
    expect(quoteIdent("sqlite", "odd name")).toBe('"odd name"');
  });
  it("qualifies with the schema except for SQLite", () => {
    expect(qualifiedName("postgres", "public", "users")).toBe('"public"."users"');
    expect(qualifiedName("mysql", "shop", "users")).toBe("`shop`.`users`");
    expect(qualifiedName("sqlite", "main", "users")).toBe('"users"');
  });
  it("builds the select statements", () => {
    expect(selectTop("postgres", "public", "t")).toBe('SELECT *\nFROM "public"."t"\nLIMIT 100;');
    expect(selectDistinct("mysql", "d", "t", "c")).toBe("SELECT DISTINCT `c`\nFROM `d`.`t`\nORDER BY `c`\nLIMIT 500;");
  });
  it("generated statements split to exactly one statement", () => {
    const sql = selectTop("postgres", "public", 'we;ird"');
    expect(splitStatements(sql)).toHaveLength(1);
  });
});

describe("startup script checks", () => {
  it("finds tables with no database in front", () => {
    expect(unqualifiedTables("SELECT * FROM orders")).toEqual(["orders"]);
    expect(unqualifiedTables("select 1 from a join b on a.id = b.id")).toEqual(["a", "b"]);
    expect(unqualifiedTables("SELECT * FROM shop.orders")).toEqual([]);
    expect(unqualifiedTables("SELECT * FROM generate_series(1, 3)")).toEqual([]);
    expect(unqualifiedTables("SET search_path TO app; SELECT 'from nowhere'")).toEqual([]);
    expect(unqualifiedTables("SELECT 1 -- from x")).toEqual([]);
  });

  it("spots words the backend refuses", () => {
    expect(hasRefusedStartupWord("DELETE FROM t")).toBe(true);
    expect(hasRefusedStartupWord("SET x = 'delete'")).toBe(false);
    expect(hasRefusedStartupWord("SELECT updated_at FROM t")).toBe(false);
  });
});

