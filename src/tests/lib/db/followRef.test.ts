import { describe, expect, it } from "vitest";
import { referenceFilter } from "@/lib/db/followRef";

const cols = [
  { name: "id", data_type: "integer" },
  { name: "code", data_type: "text" },
];

describe("referenceFilter", () => {
  it("writes one condition, a number bare and text quoted", () => {
    expect(referenceFilter("postgres", { to_columns: ["id"] }, cols, ["7"])).toBe('"id" = 7');
    expect(referenceFilter("postgres", { to_columns: ["code"] }, cols, ["it's"])).toBe(`"code" = 'it''s'`);
  });
  it("joins the columns of a composite key", () => {
    expect(referenceFilter("mysql", { to_columns: ["id", "code"] }, cols, [3, "x"])).toBe("`id` = 3 AND `code` = 'x'");
  });
  it("returns null when a value is NULL or missing, or the counts differ", () => {
    expect(referenceFilter("postgres", { to_columns: ["id"] }, cols, [null])).toBeNull();
    expect(referenceFilter("postgres", { to_columns: ["id", "code"] }, cols, ["1", undefined])).toBeNull();
    expect(referenceFilter("postgres", { to_columns: ["id"] }, cols, [])).toBeNull();
  });
  it("does not trust a value that only looks like a number in a text column", () => {
    expect(referenceFilter("postgres", { to_columns: ["code"] }, cols, ["1 OR 1=1"])).toBe(`"code" = '1 OR 1=1'`);
  });
});
