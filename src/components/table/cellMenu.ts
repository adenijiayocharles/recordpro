import type { Cell, ColumnDetail, ColumnInfo, Driver } from "@/lib/api";
import type { MenuItem } from "@/components/common/ContextMenu";
import { isBinary, plainText } from "@/lib/grid/binary";
import { copyText } from "@/lib/app/clipboard";
import { isJsonColumn } from "@/lib/grid/jsonText";
import { parseGrid, toInList, toInsertSql, toJson, toMarkdown, toTsv, type Block } from "@/lib/grid/copyFormats";
import { isNumericColumn, quickCondition, type FilterOp } from "@/lib/db/quickFilter";
import { isWindows, keys } from "@/lib/app/platform";

export interface Rect {
  r1: number;
  c1: number;
  r2: number;
  c2: number;
}

/** What a right-click needs to know. Everything the menu does goes through `actions`. */
export interface CellMenuContext {
  row: number;
  col: number;
  columns: ColumnInfo[];
  /** The text shown in a cell, edits included; `undefined` is a new row's default. */
  valueAt: (row: number, col: number) => Cell | undefined;
  rowCount: number;
  /** A dragged block that holds the clicked cell, or null. */
  block: Rect | null;
  /** Rows picked by their numbers. */
  pickedRows: number[];
  editable: boolean;
  isDeleted: (row: number) => boolean;
  driver?: Driver;
  /** The table's quoted name, for Copy as SQL. Unknown for a query result. */
  sqlTable?: string;
  /** The table's columns, to know which ones the database fills in. */
  filled?: Pick<ColumnDetail, "name" | "generated">[];
  actions: {
    viewJson: () => void;
    /** Open the row this cell's foreign key points at; absent for a column that is not one. */
    followRef?: { label: string; run: () => void };
    /** Tables with rows that point at this one. */
    referencing?: { label: string; run: () => void }[];
    editInModal: () => void;
    setNull: (cells: Rect) => void;
    quickFilter?: (column: ColumnInfo, condition: string) => void;
    notify: (message: string) => void;
    pasteText: (text: string) => void;
    pasteAsRows: (text: string) => void;
    addRow: () => void;
    cloneRows: (rows: number[]) => void;
    deleteRows: (rows: number[]) => void;
  };
}

const range = (from: number, to: number) => Array.from({ length: to - from + 1 }, (_, i) => from + i);

/** The rows an action applies to: the picked rows if the clicked row is one of them, else the dragged block's rows, else the row itself. */
export function targetRows({ row, block, pickedRows }: Pick<CellMenuContext, "row" | "block" | "pickedRows">): number[] {
  if (pickedRows.includes(row)) return pickedRows;
  if (block && row >= block.r1 && row <= block.r2) return range(block.r1, block.r2);
  return [row];
}

/** The cells an action applies to: the dragged block, or just the clicked cell. */
export function targetCells({ row, col, block }: Pick<CellMenuContext, "row" | "col" | "block">): Rect {
  return block ?? { r1: row, c1: col, r2: row, c2: col };
}

const shown = (ctx: CellMenuContext, r: number, c: number): Cell => ctx.valueAt(r, c) ?? null;

/** Whole rows, for the formats that carry column names. */
function rowsBlock(ctx: CellMenuContext, rows: number[]): Block {
  return { columns: ctx.columns, rows: rows.map((r) => ctx.columns.map((_, c) => shown(ctx, r, c))) };
}

/** The text of the cells in a rectangle as tab-separated lines, which is what Copy puts on the clipboard. */
export function cellsText(ctx: Pick<CellMenuContext, "valueAt">, cells: Rect): string {
  const lines: string[] = [];
  for (let r = cells.r1; r <= cells.r2; r++) {
    const parts: string[] = [];
    for (let c = cells.c1; c <= cells.c2; c++) {
      const v = ctx.valueAt(r, c);
      parts.push(v === null || v === undefined ? "" : plainText(v));
    }
    lines.push(parts.join("\t"));
  }
  return lines.join("\n");
}

const looksLikeJson = (v: Cell | undefined) => {
  if (typeof v !== "string" || !/^\s*[[{]/.test(v)) return false;
  try {
    JSON.parse(v);
    return true;
  } catch {
    return false;
  }
};

const clip = (text: string, max = 28) => (text.length > max ? text.slice(0, max - 1) + "…" : text);

/** What Paste would do with a block of text: cell by cell from a starting cell, or one value over a dragged block. */
export function planPaste(
  text: string,
  at: { row: number; col: number },
  block: Rect | null,
  size: { rows: number; cols: number },
  isDeleted: (row: number) => boolean,
): { sets: { row: number; col: number; text: string }[]; clipped: number } {
  const grid = parseGrid(text);
  const sets: { row: number; col: number; text: string }[] = [];
  let clipped = 0;
  if (grid.length === 1 && grid[0].length === 1) {
    const cells = block ?? { r1: at.row, c1: at.col, r2: at.row, c2: at.col };
    for (let r = cells.r1; r <= cells.r2; r++) {
      if (isDeleted(r)) continue;
      for (let c = cells.c1; c <= cells.c2; c++) sets.push({ row: r, col: c, text: grid[0][0] });
    }
    return { sets, clipped };
  }
  grid.forEach((line, i) =>
    line.forEach((value, j) => {
      const row = at.row + i;
      const col = at.col + j;
      if (row >= size.rows || col >= size.cols) clipped++;
      else if (!isDeleted(row)) sets.push({ row, col, text: value });
    }),
  );
  return { sets, clipped };
}

/** Pasted text as new rows: one row per line, cells by column order. Empty is left to the default, NULL or \N is NULL. */
export function planNewRows(text: string, columnCount: number): (string | null | undefined)[][] {
  return parseGrid(text)
    .filter((line) => line.some((v) => v !== ""))
    .map((line) => line.slice(0, columnCount).map((v) => (v === "" ? undefined : v === "NULL" || v === "\\N" ? null : v)));
}

/** The right-click menu for a cell. Groups with nothing in them are left out. */
export function buildCellMenu(ctx: CellMenuContext): MenuItem[] {
  const { row, col, columns, actions } = ctx;
  const column = columns[col];
  const value = ctx.valueAt(row, col);
  const rows = targetRows(ctx);
  const cells = targetCells(ctx);
  const many = rows.length > 1;
  const live = ctx.editable && !ctx.isDeleted(row);
  const copy = (text: string) => () => void copyText(text).then((ok) => ok || actions.notify("The clipboard is not available"));

  const groups: MenuItem[][] = [];

  const top: MenuItem[] = [];
  if (isJsonColumn(column) || looksLikeJson(value)) top.push({ label: "View as JSON", onSelect: actions.viewJson });
  if (actions.followRef && value !== null && value !== undefined) top.push({ label: actions.followRef.label, shortcut: isWindows() ? "Ctrl+click" : "⌘-click", onSelect: actions.followRef.run });
  if (actions.referencing?.length) top.push({ label: "Referencing rows", submenu: actions.referencing.map((r) => ({ label: r.label, onSelect: r.run })) });
  if (ctx.editable) {
    top.push({ label: "Expanded edit", shortcut: keys("Shift-Enter"), disabled: !live, hint: live ? undefined : "This row is marked for deletion", onSelect: actions.editInModal });
    top.push({
      label: "Set as NULL",
      disabled: !live || column.not_null,
      hint: column.not_null ? `${column.name} cannot be NULL` : undefined,
      onSelect: () => actions.setNull(cells),
    });
  }
  groups.push(top);

  if (actions.quickFilter && ctx.driver && value !== undefined) {
    const driver = ctx.driver;
    const apply = (op: FilterOp) => () => actions.quickFilter?.(column, quickCondition(driver, column, op, value));
    const text = value === null ? "NULL" : clip(plainText(value));
    const entries: MenuItem[] = [
      { label: value === null ? "is NULL" : `= ${text}`, onSelect: apply("eq") },
      { label: value === null ? "is not NULL" : `≠ ${text}`, onSelect: apply("ne") },
    ];
    if (value !== null) {
      entries.push({ label: `> ${text}`, onSelect: apply("gt") }, { label: `< ${text}`, onSelect: apply("lt") }, { label: `≥ ${text}`, onSelect: apply("ge") }, { label: `≤ ${text}`, onSelect: apply("le") });
      if (!isNumericColumn(column) && !isBinary(value)) entries.push({ label: `contains ${text}`, onSelect: apply("contains") });
      entries.push({ separator: true }, { label: "is NULL", onSelect: apply("null") }, { label: "is not NULL", onSelect: apply("not_null") });
    }
    groups.push([{ label: "Quick filter", submenu: entries }]);
  }

  const copies: MenuItem[] = [
    { label: "Copy", shortcut: keys("Mod-c"), disabled: value === undefined, onSelect: copy(cellsText(ctx, cells)) },
    { label: "Copy column name", onSelect: copy(column.name) },
    { label: many ? `Copy ${rows.length} rows as TSV for Excel` : "Copy row as TSV for Excel", onSelect: copy(toTsv(rowsBlock(ctx, rows))) },
    { label: many ? `Copy ${rows.length} rows as JSON` : "Copy row as JSON", onSelect: copy(toJson(rowsBlock(ctx, rows))) },
    { label: many ? `Copy ${rows.length} rows as Markdown` : "Copy row as Markdown", onSelect: copy(toMarkdown(rowsBlock(ctx, rows))) },
  ];
  if (ctx.sqlTable && ctx.driver) {
    const { driver, sqlTable } = ctx;
    copies.push({ label: many ? `Copy ${rows.length} rows as SQL` : "Copy row as SQL", onSelect: copy(toInsertSql(driver, sqlTable, rowsBlock(ctx, rows), ctx.filled)) });
  }
  if (ctx.driver) {
    const { driver } = ctx;
    copies.push({ label: "Copy for IN statement", onSelect: copy(toInList(driver, column, rows.map((r) => shown(ctx, r, col)))) });
  }
  groups.push(copies);

  if (ctx.editable) {
    const read = (then: (text: string) => void) => () => {
      navigator.clipboard
        ?.readText()
        .then(then)
        .catch(() => actions.notify(`Paste was blocked here. Use ${keys("Mod-v")} in the grid instead.`));
    };
    groups.push([
      { label: "Paste", shortcut: keys("Mod-v"), disabled: !live, onSelect: read(actions.pasteText) },
      { label: "Paste as new rows", onSelect: read(actions.pasteAsRows) },
    ]);
    groups.push([
      { label: "Add row", onSelect: actions.addRow },
      { label: many ? `Clone ${rows.length} rows` : "Clone row", onSelect: () => actions.cloneRows(rows) },
      { label: many ? `Delete ${rows.length} rows` : "Delete row", danger: true, onSelect: () => actions.deleteRows(rows) },
    ]);
  }

  return groups
    .filter((g) => g.length > 0)
    .flatMap((g, i) => (i === 0 ? g : [{ separator: true } as MenuItem, ...g]));
}
