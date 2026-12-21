import { describe, expect, it } from "vitest";
import { buildType, defaultType, sizeProblem, typesFor } from "@/lib/db/columnTypes";

const pick = (driver: "postgres" | "mysql" | "sqlite", name: string) => {
  const type = typesFor(driver).find((x) => x.name === name);
  if (!type) throw new Error(`no ${name}`);
  return { type, a: "", b: "", unsigned: false, array: false };
};

describe("column types", () => {
  it("lists types for each SQL database and none for the others", () => {
    expect(typesFor("postgres").length).toBeGreaterThan(40);
    expect(typesFor("mysql").map((x) => x.name)).toEqual(expect.arrayContaining(["varchar", "mediumtext", "longblob", "year", "json"]));
    expect(typesFor("sqlite").map((x) => x.name)).toEqual(expect.arrayContaining(["integer", "text", "blob", "real", "numeric"]));
    expect(typesFor("mongodb")).toEqual([]);
    expect(typesFor("redis")).toEqual([]);
  });

  it("has no duplicate names within a database and only plain names", () => {
    for (const d of ["postgres", "mysql", "sqlite"] as const) {
      const names = typesFor(d).map((x) => x.name);
      expect(new Set(names).size).toBe(names.length);
      for (const n of names) expect(n).toMatch(/^[a-z][a-z0-9_ ]*$/);
    }
  });

  it("writes a length, a precision with scale, and leaves a missing optional size out", () => {
    expect(buildType({ ...pick("postgres", "varchar"), a: "255" })).toBe("varchar(255)");
    expect(buildType({ ...pick("postgres", "numeric"), a: "10", b: "2" })).toBe("numeric(10,2)");
    expect(buildType({ ...pick("postgres", "numeric"), a: "10" })).toBe("numeric(10)");
    expect(buildType({ ...pick("postgres", "numeric") })).toBe("numeric");
    expect(buildType({ ...pick("postgres", "timestamptz"), a: "3" })).toBe("timestamptz(3)");
    expect(buildType({ ...pick("postgres", "text"), a: "99" })).toBe("text");
  });

  it("adds unsigned and array only where they apply", () => {
    expect(buildType({ ...pick("mysql", "bigint"), unsigned: true })).toBe("bigint unsigned");
    expect(buildType({ ...pick("mysql", "decimal"), a: "12", b: "2", unsigned: true })).toBe("decimal(12,2) unsigned");
    expect(buildType({ ...pick("mysql", "varchar"), a: "20", unsigned: true })).toBe("varchar(20)");
    expect(buildType({ ...pick("postgres", "integer"), array: true })).toBe("integer[]");
  });

  it("keeps only digits in a size, so nothing else reaches the SQL", () => {
    expect(buildType({ ...pick("postgres", "varchar"), a: "25); DROP TABLE t; --" })).toBe("varchar(25)");
    expect(buildType({ ...pick("postgres", "varchar"), a: "abc" })).toBe("varchar");
    expect(buildType({ ...pick("postgres", "varchar"), a: "007" })).toBe("varchar(7)");
  });

  it("asks for a required length and a sensible scale", () => {
    expect(sizeProblem(pick("mysql", "varchar"))).toBe("Give a length");
    expect(sizeProblem({ ...pick("mysql", "varchar"), a: "0" })).toBe("Give a length");
    expect(sizeProblem({ ...pick("mysql", "varchar"), a: "10" })).toBeNull();
    expect(sizeProblem({ ...pick("postgres", "char") })).toBeNull();
    expect(sizeProblem({ ...pick("postgres", "numeric"), a: "5", b: "6" })).toMatch(/scale/);
    expect(sizeProblem({ ...pick("postgres", "numeric"), b: "2" })).toMatch(/precision/);
  });

  it("starts on a common type", () => {
    expect(defaultType("postgres")?.name).toBe("text");
    expect(defaultType("mysql")?.name).toBe("varchar");
    expect(defaultType("mongodb")).toBeUndefined();
  });
});
