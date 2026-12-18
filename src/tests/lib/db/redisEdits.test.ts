import { describe, expect, it } from "vitest";
import { entryEdit, entryFields, removeEdit } from "@/lib/db/redisEdits";

describe("entryEdit", () => {
  it("turns each kind's form into the change the backend takes", () => {
    expect(entryEdit("hash", { field: "a", value: "1" }, true)).toEqual({ op: "hash_set", field: "a", value: "1" });
    expect(entryEdit("list", { value: "x" }, true)).toEqual({ op: "list_push", value: "x" });
    expect(entryEdit("list", { index: "2", value: "x" }, false)).toEqual({ op: "list_set", index: 2, value: "x" });
    expect(entryEdit("set", { member: "m" }, true)).toEqual({ op: "set_add", member: "m" });
    expect(entryEdit("zset", { member: "m", score: "3.5" }, true)).toEqual({ op: "z_add", member: "m", score: 3.5 });
  });
  it("refuses a sorted-set score that is not a number", () => {
    expect(entryEdit("zset", { member: "m", score: "" }, true)).toBe("A score must be a number");
    expect(entryEdit("zset", { member: "m", score: "abc" }, true)).toBe("A score must be a number");
  });
});

describe("removeEdit", () => {
  it("names the part of the row that identifies it for each kind", () => {
    expect(removeEdit("hash", ["f", "v"])).toEqual({ op: "hash_delete", field: "f" });
    expect(removeEdit("set", ["0", "m"])).toEqual({ op: "set_remove", member: "m" });
    expect(removeEdit("zset", ["m", "1"])).toEqual({ op: "z_remove", member: "m" });
  });
});

describe("entryFields", () => {
  it("fixes the identifying field when changing a row, and leaves it open when adding", () => {
    expect(entryFields("hash", ["f", "v"])[0]).toMatchObject({ name: "field", value: "f", fixed: true });
    expect(entryFields("hash")[0]).toMatchObject({ name: "field", fixed: false });
    expect(entryFields("list")).toHaveLength(1);
    expect(entryFields("list", ["1", "x"]).map((f) => f.name)).toEqual(["index", "value"]);
    expect(entryFields("zset", ["m", "2"]).map((f) => f.name)).toEqual(["member", "score"]);
  });
});
