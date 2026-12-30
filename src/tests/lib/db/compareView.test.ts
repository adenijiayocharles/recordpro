import { describe, expect, it } from "vitest";
import type { ColumnInfo } from "@/lib/api";
import { defaultKey, shownValue, sharedColumns } from "@/lib/db/compareView";

const col = (name: string, primary_key = false): ColumnInfo => ({ name, data_type: "text", not_null: false, primary_key, foreign_key: false });

describe("compare helpers", () => {
  it("finds shared columns by name, ignoring case, in the first table's order", () => {
    expect(sharedColumns([col("id"), col("Name"), col("x")], [col("NAME"), col("id"), col("y")]).map((c) => c.name)).toEqual(["id", "Name"]);
  });

  it("defaults the key to the first table's primary key when the other table has it", () => {
    expect(defaultKey([col("id", true), col("a")], [col("a"), col("ID")])).toEqual(["id"]);
    expect(defaultKey([col("a", true), col("b", true)], [col("a"), col("b")])).toEqual(["a", "b"]);
    expect(defaultKey([col("id", true)], [col("other")])).toEqual([]);
    expect(defaultKey([col("a")], [col("a")])).toEqual([]);
  });

  it("writes NULL and empty text out", () => {
    expect([shownValue("1"), shownValue(null), shownValue("")]).toEqual(["1", "NULL", "''"]);
  });
});
