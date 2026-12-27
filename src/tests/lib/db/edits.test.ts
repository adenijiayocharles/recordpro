import { describe, expect, it } from "vitest";
import type { RowEdit, Value } from "@/lib/api";
import { addInsert, addInsertValues, cellText, editCell, editInsertCell, insertsOf, keyOf, removeInsert, setDeleted, toggleDelete } from "@/lib/db/edits";

const key = (id: string): Value[] => [{ column: "id", value: id }];

describe("row edits", () => {
  it("marks several rows for deletion at once without flipping ones already marked", () => {
    let e = toggleDelete(editCell([], key("2"), "name", "a", "b"), key("1"));
    e = setDeleted(e, [key("1"), key("2"), key("3")], true);
    expect(e.filter((x) => x.kind === "delete")).toHaveLength(3);
    expect(e.some((x) => x.kind === "update")).toBe(false);
    e = setDeleted(e, [key("1"), key("3")], false);
    expect(e).toEqual([{ kind: "delete", key: key("2") }]);
  });

  it("edits a cell, merges further edits to the row, and drops edits that restore the original", () => {
    let e: RowEdit[] = [];
    e = editCell(e, key("1"), "name", "Ann", "Anna");
    expect(e).toEqual([{ kind: "update", key: key("1"), set: [{ column: "name", value: "Anna" }], expect: [{ column: "name", cell: "Ann" }] }]);
    e = editCell(e, key("1"), "plan", "free", null);
    expect((e[0] as { set: Value[] }).set.map((v) => v.column)).toEqual(["name", "plan"]);
    e = editCell(e, key("1"), "name", "Ann", "Ann");
    expect((e[0] as { set: Value[] }).set).toEqual([{ column: "plan", value: null }]);
    e = editCell(e, key("1"), "plan", "free", "free");
    expect(e).toEqual([]);
  });

  it("keeps other rows' edits untouched, by identity", () => {
    let e = editCell([], key("1"), "name", "a", "b");
    const first = e[0];
    e = editCell(e, key("2"), "name", "c", "d");
    expect(e[0]).toBe(first);
    expect(e).toHaveLength(2);
  });

  it("a delete replaces the row's updates and toggles off again", () => {
    let e = editCell([], key("1"), "name", "a", "b");
    e = toggleDelete(e, key("1"));
    expect(e).toEqual([{ kind: "delete", key: key("1") }]);
    e = toggleDelete(e, key("1"));
    expect(e).toEqual([]);
  });

  it("new rows are edited and removed by their order among new rows", () => {
    let e: RowEdit[] = editCell([], key("9"), "name", "a", "b");
    e = addInsert(addInsert(e));
    e = editInsertCell(e, 1, "name", "second");
    e = editInsertCell(e, 0, "name", "first");
    expect(insertsOf(e).map((i) => i.values[0].value)).toEqual(["first", "second"]);
    e = editInsertCell(e, 0, "name", undefined);
    expect(insertsOf(e)[0].values).toEqual([]);
    e = removeInsert(e, 0);
    expect(insertsOf(e).map((i) => i.values[0].value)).toEqual(["second"]);
    expect(e[0].kind).toBe("update");
  });

  it("identifies rows by key and shows cells as text", () => {
    expect(keyOf(key("1"))).not.toBe(keyOf(key("2")));
    expect(cellText(null)).toBeNull();
    expect(cellText(5)).toBe("5");
    expect(cellText(true)).toBe("true");
  });
});

describe("what an update replaces", () => {
  it("records each changed cell as it was loaded, and forgets it with the change", () => {
    let e = editCell([], key("1"), "n", 5, "6");
    e = editCell(e, key("1"), "b", { $binary: 1, $hex: "00" }, null);
    expect((e[0] as { expect: unknown }).expect).toEqual([{ column: "n", cell: 5 }, { column: "b", cell: { $binary: 1, $hex: "00" } }]);
    // Typing the loaded value back drops the change.
    e = editCell(e, key("1"), "n", 5, "5");
    expect((e[0] as { expect: unknown }).expect).toEqual([{ column: "b", cell: { $binary: 1, $hex: "00" } }]);
  });
});

describe("new rows with values", () => {
  it("adds a row that already has its values, after existing edits", () => {
    const e = addInsertValues(addInsert([]), [{ column: "name", value: "ann" }, { column: "note", value: null }]);
    expect(insertsOf(e)).toEqual([{ kind: "insert", values: [] }, { kind: "insert", values: [{ column: "name", value: "ann" }, { column: "note", value: null }] }]);
  });
});
