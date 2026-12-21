import { describe, expect, it } from "vitest";
import { joinFilter, literalFor, quickCondition } from "@/lib/db/quickFilter";
import { sqlString } from "@/lib/db/sql";

const status = { name: "status", data_type: "text" };
const id = { name: "id", data_type: "bigint" };

describe("quick filter", () => {
  it("quotes text and leaves plain numbers bare in number columns", () => {
    expect(quickCondition("postgres", status, "eq", "paid")).toBe(`"status" = 'paid'`);
    expect(quickCondition("mysql", id, "gt", "10")).toBe("`id` > 10");
    expect(quickCondition("sqlite", id, "le", "-4.5")).toBe(`"id" <= -4.5`);
    // Not a plain number: it stays text, so it cannot break out of the condition.
    expect(quickCondition("postgres", id, "eq", "1; DROP TABLE t")).toBe(`"id" = '1; DROP TABLE t'`);
  });

  it("doubles quotes, and backslashes in MySQL only", () => {
    expect(sqlString("postgres", "it's ab")).toBe("'it''s ab'");
    expect(sqlString("mysql", "it's a\\b")).toBe("'it''s a\\\\b'");
    // PostgreSQL: E'' reads a backslash as an escape whatever standard_conforming_strings says, so `\'` cannot end the string.
    expect(sqlString("postgres", "it's a\\b")).toBe("E'it''s a\\\\b'");
    expect(sqlString("postgres", "x\\' OR 1=1 --")).toBe("E'x\\\\'' OR 1=1 --'");
    expect(sqlString("sqlite", "a\\b")).toBe("'a\\b'");
    expect(quickCondition("postgres", status, "eq", "x' OR '1'='1")).toBe(`"status" = 'x'' OR ''1''=''1'`);
  });

  it("handles NULL on its own terms", () => {
    expect(quickCondition("postgres", status, "eq", null)).toBe(`"status" IS NULL`);
    expect(quickCondition("postgres", status, "ne", null)).toBe(`"status" IS NOT NULL`);
    expect(quickCondition("postgres", status, "null", "x")).toBe(`"status" IS NULL`);
    expect(quickCondition("postgres", status, "not_null", "x")).toBe(`"status" IS NOT NULL`);
    expect(literalFor("postgres", status, null)).toBe("NULL");
  });

  it("escapes LIKE wildcards with a character that means the same in every database", () => {
    expect(quickCondition("postgres", status, "contains", "50%_off!")).toBe(`"status" LIKE '%50!%!_off!!%' ESCAPE '!'`);
    expect(quickCondition("mysql", status, "contains", "a\\b")).toBe("`status` LIKE '%a\\\\b%' ESCAPE '!'");
  });

  it("adds to a filter already in force", () => {
    expect(joinFilter("", "a = 1")).toBe("a = 1");
    expect(joinFilter("  ", "a = 1")).toBe("a = 1");
    expect(joinFilter("x = 2 OR y = 3", "a = 1")).toBe("(x = 2 OR y = 3) AND a = 1");
  });
});
