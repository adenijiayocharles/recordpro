import { describe, expect, it, vi } from "vitest";
import { buildCellMenu, cellsText, planNewRows, planPaste, targetRows, type CellMenuContext } from "@/components/table/cellMenu";
import type { ColumnInfo } from "@/lib/api";

const col = (name: string, data_type: string, not_null = false) => ({ name, data_type, not_null, primary_key: false }) as ColumnInfo;
const columns = [col("id", "int", true), col("name", "text"), col("meta", "jsonb")];
const data = [
  ["1", "ann", '{"a":1}'],
  ["2", "bob", null],
];

function ctx(over: Partial<CellMenuContext> = {}): CellMenuContext {
  const fn = () => vi.fn();
  return {
    row: 0,
    col: 1,
    columns,
    valueAt: (r, c) => data[r]?.[c],
    rowCount: 2,
    block: null,
    pickedRows: [],
    editable: true,
    isDeleted: () => false,
    driver: "postgres",
    sqlTable: '"public"."t"',
    actions: { viewJson: fn(), editInModal: fn(), setNull: fn(), quickFilter: fn(), notify: fn(), pasteText: fn(), pasteAsRows: fn(), addRow: fn(), cloneRows: fn(), deleteRows: fn() },
    ...over,
  };
}

const labels = (items: ReturnType<typeof buildCellMenu>) => items.map((i) => ("separator" in i ? "-" : i.label));

describe("cell menu", () => {
  it("offers the whole set in an editable table", () => {
    expect(labels(buildCellMenu(ctx()))).toEqual([
      "Expanded edit", "Set as NULL", "-", "Quick filter", "-",
      "Copy", "Copy column name", "Copy row as TSV for Excel", "Copy row as JSON", "Copy row as Markdown", "Copy row as SQL", "Copy for IN statement", "-",
      "Paste", "Paste as new rows", "-", "Add row", "Clone row", "Delete row",
    ]);
  });

  it("offers Go to the referenced row on a foreign key cell that has a value", () => {
    const run = vi.fn();
    const base = ctx().actions;
    const menu = buildCellMenu(ctx({ actions: { ...base, followRef: { label: "Go to customers", run } } }));
    expect(labels(menu)[0]).toBe("Go to customers");
    const first = menu[0];
    if (!("label" in first) || !first.onSelect) throw new Error("expected an item");
    first.onSelect();
    expect(run).toHaveBeenCalledTimes(1);
    // A NULL value points at nothing.
    expect(labels(buildCellMenu(ctx({ col: 2, row: 1, actions: { ...base, followRef: { label: "Go to customers", run } } })))[0]).not.toBe("Go to customers");
  });

  it("shows View as JSON on json columns and on text that is JSON", () => {
    expect(labels(buildCellMenu(ctx({ col: 2 })))[0]).toBe("View as JSON");
    expect(labels(buildCellMenu(ctx({ col: 1, valueAt: () => '{"x": [1]}' })))[0]).toBe("View as JSON");
    expect(labels(buildCellMenu(ctx({ col: 1 })))[0]).not.toBe("View as JSON");
  });

  it("leaves out editing, SQL and filtering where they cannot apply", () => {
    const l = labels(buildCellMenu(ctx({ editable: false, sqlTable: undefined, driver: undefined, actions: { ...ctx().actions, quickFilter: undefined } })));
    expect(l).toEqual(["Copy", "Copy column name", "Copy row as TSV for Excel", "Copy row as JSON", "Copy row as Markdown"]);
  });

  it("disables Set as NULL on a NOT NULL column and everything on a deleted row", () => {
    const find = (items: ReturnType<typeof buildCellMenu>, label: string) => items.find((i) => !("separator" in i) && i.label === label) as { disabled?: boolean };
    expect(find(buildCellMenu(ctx({ col: 0 })), "Set as NULL").disabled).toBe(true);
    expect(find(buildCellMenu(ctx({ col: 1 })), "Set as NULL").disabled).toBe(false);
    const gone = buildCellMenu(ctx({ isDeleted: () => true }));
    expect(find(gone, "Set as NULL").disabled).toBe(true);
    expect(find(gone, "Paste").disabled).toBe(true);
  });

  it("applies to the picked rows or the dragged block when the clicked row is in it", () => {
    expect(targetRows({ row: 1, block: null, pickedRows: [] })).toEqual([1]);
    expect(targetRows({ row: 1, block: null, pickedRows: [0, 1] })).toEqual([0, 1]);
    expect(targetRows({ row: 3, block: null, pickedRows: [0, 1] })).toEqual([3]);
    expect(targetRows({ row: 2, block: { r1: 1, c1: 0, r2: 3, c2: 1 }, pickedRows: [] })).toEqual([1, 2, 3]);
    const many = labels(buildCellMenu(ctx({ pickedRows: [0, 1] })));
    expect(many).toContain("Clone 2 rows");
    expect(many).toContain("Delete 2 rows");
  });

  it("filters on what is in the cell", () => {
    const c = ctx();
    const item = buildCellMenu(c).find((i) => !("separator" in i) && i.label === "Quick filter") as { submenu: { label?: string; onSelect?: () => void }[] };
    expect(item.submenu.map((s) => s.label)).toEqual(["= ann", "≠ ann", "> ann", "< ann", "≥ ann", "≤ ann", "contains ann", undefined, "is NULL", "is not NULL"]);
    item.submenu[0].onSelect?.();
    expect(c.actions.quickFilter).toHaveBeenCalledWith(columns[1], `"name" = 'ann'`);
  });

  it("reads a rectangle of cells as tab-separated lines", () => {
    expect(cellsText({ valueAt: (r, c) => data[r][c] }, { r1: 0, c1: 0, r2: 1, c2: 1 })).toBe("1\tann\n2\tbob");
    expect(cellsText({ valueAt: (r, c) => data[r][c] }, { r1: 1, c1: 2, r2: 1, c2: 2 })).toBe("");
  });

  it("pastes one value over a block and a grid from the clicked cell, dropping what does not fit", () => {
    const size = { rows: 3, cols: 3 };
    expect(planPaste("x", { row: 0, col: 1 }, { r1: 0, c1: 1, r2: 1, c2: 1 }, size, () => false).sets).toEqual([
      { row: 0, col: 1, text: "x" },
      { row: 1, col: 1, text: "x" },
    ]);
    const grid = planPaste("a\tb\nc\td", { row: 2, col: 2 }, null, size, () => false);
    expect(grid.sets).toEqual([{ row: 2, col: 2, text: "a" }]);
    expect(grid.clipped).toBe(3);
    expect(planPaste("x", { row: 0, col: 0 }, null, size, (r) => r === 0).sets).toEqual([]);
  });

  it("turns pasted lines into new rows", () => {
    expect(planNewRows("1\tann\t\n\n2\tNULL\t{}\n", 3)).toEqual([["1", "ann", undefined], ["2", null, "{}"]]);
    expect(planNewRows("1\t2\t3\t4", 2)).toEqual([["1", "2"]]);
  });

  it("lists the tables that reference the row", () => {
    const run = vi.fn();
    const menu = buildCellMenu(ctx({ actions: { ...ctx().actions, referencing: [{ label: "orders (customer_id)", run }] } }));
    const entry = menu.find((i) => !("separator" in i) && i.label === "Referencing rows");
    expect(entry).toMatchObject({ submenu: [{ label: "orders (customer_id)", onSelect: run }] });
    expect(labels(buildCellMenu(ctx({ actions: { ...ctx().actions, referencing: [] } })))).not.toContain("Referencing rows");
  });
});
