import { isBinary, plainText } from "@/lib/grid/binary";
import { CellEditor } from "@/components/table/CellEditor";
import { JsonPanel } from "@/components/table/JsonPanel";
import { CellModal } from "@/components/dialogs/CellModal";
import { ContextMenu, type MenuItem } from "@/components/common/ContextMenu";
import { asksForMenu, openMenuOn } from "@/lib/hooks/useKeyboardMenu";
import { buildCellMenu, cellsText, planNewRows, planPaste, targetCells } from "@/components/table/cellMenu";
import { useFlash } from "@/lib/hooks/useFlash";
import { cellColor, cellText } from "@/lib/grid/cellDisplay";
import { useEffect, useLayoutEffect, useMemo, useRef, useState } from "react";
import { columnSizingFeature, createColumnHelper, tableFeatures, useTable } from "@tanstack/react-table";
import { useVirtualizer } from "@tanstack/react-virtual";
import { Icon, PATHS } from "@/components/common/Icon";
import { useSettings } from "@/lib/app/settings";
import { KINDS, MIN_COLUMN_WIDTH, columnWidth, kindOf, type Kind } from "@/lib/grid/columnKind";
import type { Cell, ColumnInfo, Driver, Sort, ColumnDetail } from "@/lib/api";
import { isWindows } from "@/lib/app/platform";

const ROW_HEIGHTS = { compact: 24, normal: 29, tall: 36 } as const;
const NUM_WIDTH = 64;
/** Height of the sticky header row (34px in styles.css). */
const HEAD_HEIGHT = 34;

interface Meta {
  kind: Kind;
  info: ColumnInfo;
}

// Sorting is done by the database (only one page is ever in memory), so the
// grid registers sizing only and shows whatever sort it is given.
const features = tableFeatures({ columnSizingFeature });
const helper = createColumnHelper<typeof features, Cell[]>();

/** What the grid needs to make rows editable. Leave it out for a read-only grid. */
export interface GridEdit {
  /** Rows from the database; rows after them are new, unsaved ones. */
  loadedCount: number;
  /** The value to show, with this row's pending edits applied. `undefined` is "use the default" in a new row. */
  valueAt: (row: number, column: string, raw: Cell) => Cell | undefined;
  rowState: (row: number) => "deleted" | "new" | undefined;
  isChanged: (row: number, column: string) => boolean;
  /** `null` sets NULL. */
  commit: (row: number, column: string, text: string | null) => void;
  /** The rows picked by their numbers, from the first to the last (inclusive), or null. */
  selection: { from: number; to: number } | null;
  onSelect: (range: { from: number; to: number } | null) => void;
  /** A new empty row at the end. */
  addRow: () => void;
  /** New rows holding copies of these rows' values, leaving out the key and generated columns. */
  cloneRows: (rows: number[]) => void;
  /** Mark these rows for deletion (or ask first, as the setting says). */
  deleteRows: (rows: number[]) => void;
  /** New rows with these values, one entry per column in order; `undefined` leaves the default. */
  addRows: (rows: (string | null | undefined)[][]) => void;
}

interface Props {
  columns: ColumnInfo[];
  rows: Cell[][];
  /** Row number of the first row, minus one, so page 2 starts at 501. */
  offset: number;
  /** Omit `onSort` for a grid that cannot sort, such as query results. */
  sort?: Sort | null;
  onSort?: (column: string) => void;
  selectedColumn: string | null;
  onSelectColumn: (column: ColumnInfo) => void;
  /** Changes when the data behind the rows changes, to scroll back to the top. */
  resetKey: string;
  edit?: GridEdit;
  /** Lets the right-click menu write SQL (Copy as SQL needs `sqlTable`) and build filters. */
  driver?: Driver;
  /** The table's quoted name, such as "public"."orders". */
  sqlTable?: string;
  filled?: Pick<ColumnDetail, "name" | "generated">[];
  /** Add a condition to the table's filter; leave out where there is no filter. */
  onQuickFilter?: (column: ColumnInfo, condition: string) => void;
  /** Foreign key columns: ⌘-click on a value (or the menu item) opens the row it points at. */
  follow?: { has: (column: string) => boolean; label: (column: string) => string; go: (row: number, column: string) => void };
  /** Tables with rows that point at this row, for the right-click menu. */
  referencing?: (row: number) => { label: string; run: () => void }[];
}

/** Whether a row still holds what it did; binary values are new objects on each load. */
function sameCells(a: Cell[], b: Cell[] | undefined): boolean {
  return a === b || (!!b && a.length === b.length && a.every((v, i) => v === b[i] || JSON.stringify(v) === JSON.stringify(b[i])));
}

export function DataGrid({ columns, rows, offset, sort = null, onSort, selectedColumn, onSelectColumn, resetKey, edit, driver, sqlTable, filled, onQuickFilter, follow, referencing }: Props) {
  const st = useSettings();
  const { nullText } = st;
  const rowH = ROW_HEIGHTS[st.rowHeight];
  const showNumbers = st.rowNumbers || !!edit;
  const numWidth = showNumbers ? NUM_WIDTH : 0;
  const scrollRef = useRef<HTMLDivElement>(null);
  type Span = { r1: number; c1: number; r2: number; c2: number };
  // `span` is set when the editor was opened over several selected cells: its value goes to all of them.
  const [editing, setEditing] = useState<{ row: number; col: string; cells: Cell[]; span?: Span; typed?: string } | null>(null);
  // Dragging across cells selects a block of them; typing a value then sets every cell in it.
  const [range, setRange] = useState<Span | null>(null);
  const [selecting, setSelecting] = useState(false);
  const cellDrag = useRef<{ r: number; c: number; moved: boolean } | null>(null);
  /** Let go of the dragged block, and of the rows it had picked for the trash icon. */
  const clearRange = () => {
    if (range) editRef.current?.onSelect(null);
    setRange(null);
  };
  const multi = range !== null && (range.r1 !== range.r2 || range.c1 !== range.c2);
  const inRange = (row: number, col: number) => multi && row >= range.r1 && row <= range.r2 && col >= range.c1 && col <= range.c2;
  // Dragging down the row numbers picks a run of rows; a plain click on the only picked row lets go of it.
  const drag = useRef<{ anchor: number; moved: boolean; wasOnly: boolean } | null>(null);
  const editRef = useRef(edit);
  const live = useRef({ range, rows, doubleClick: st.doubleClickEdit, headerIds: [] as string[] });
  useEffect(() => {
    editRef.current = edit;
    live.current = { range, rows, doubleClick: st.doubleClickEdit, headerIds: live.current.headerIds };
  });
  useEffect(() => {
    const up = () => {
      const d = drag.current;
      drag.current = null;
      if (d && !d.moved && d.wasOnly) editRef.current?.onSelect(null);
      const c = cellDrag.current;
      cellDrag.current = null;
      setSelecting(false);
      // In click-to-edit mode, letting go over a block opens it for editing right away.
      const { range: r, doubleClick, headerIds } = live.current;
      if (c?.moved && r && editRef.current && !doubleClick && headerIds[r.c1]) setEditing({ row: r.r1, col: headerIds[r.c1], cells: live.current.rows[r.r1], span: r });
    };
    window.addEventListener("mouseup", up);
    return () => window.removeEventListener("mouseup", up);
  }, []);
  const picked = (row: number) => !!edit?.selection && row >= Math.min(edit.selection.from, edit.selection.to) && row <= Math.max(edit.selection.from, edit.selection.to);
  const [active, setActive] = useState<{ row: number; col: number } | null>(null);
  // Right-click menu on a cell, and the side panel that shows a JSON cell.
  const [menu, setMenu] = useState<{ x: number; y: number; items: MenuItem[] } | null>(null);
  // `cells` is the row as it was when opened.
  const [jsonView, setJsonView] = useState<{ row: number; col: string; cells: Cell[] } | null>(null);
  const [modal, setModal] = useState<{ row: number; col: number; cells: Cell[] } | null>(null);
  const [notice, flashNotice] = useFlash<string>(3500);
  const gridRef = useRef<HTMLDivElement>(null);
  useEffect(() => {
    setEditing(null);
    setActive(null);
    setJsonView(null);
    setMenu(null);
    setModal(null);
  }, [resetKey, columns]);

  // Rows can change under an open cell (a filter, a reload). What is open there
  // would then be saved to whichever row took its place, so it closes.
  useLayoutEffect(() => {
    const moved = (open: { row: number; cells: Cell[] } | null) => !!open && !sameCells(open.cells, rows[open.row]);
    if (moved(jsonView)) setJsonView(null);
    if (moved(modal)) setModal(null);
    if (moved(editing)) setEditing(null);
  }, [rows, jsonView, modal, editing]);

  const meta = useMemo(() => {
    const byId = new Map<string, Meta>();
    for (const info of columns) byId.set(info.name, { kind: kindOf(info.name, info.data_type), info });
    return byId;
  }, [columns]);

  const defs = useMemo(
    () =>
      helper.columns(
        columns.map((info, i) =>
          helper.accessor((row) => row[i], {
            id: info.name,
            header: info.name,
            size: Math.min(st.maxColumnWidth, columnWidth(info.name, meta.get(info.name)!.kind)),
          }),
        ),
      ),
    [columns, meta, st.maxColumnWidth],
  );

  // Widths the user has dragged. A different table starts from the defaults again.
  const [dragged, setDragged] = useState<Record<string, number>>({});
  useEffect(() => setDragged({}), [columns]);
  const widthOf = (id: string, fallback: number) => dragged[id] ?? fallback;

  const startResize = (e: React.PointerEvent<HTMLDivElement>, id: string, from: number) => {
    e.preventDefault();
    const startX = e.clientX;
    const el = e.currentTarget;
    el.setPointerCapture(e.pointerId);
    const move = (ev: PointerEvent) =>
      setDragged((d) => ({ ...d, [id]: Math.max(MIN_COLUMN_WIDTH, Math.round(from + ev.clientX - startX)) }));
    const stop = () => {
      el.removeEventListener("pointermove", move);
      el.removeEventListener("pointerup", stop);
      el.removeEventListener("pointercancel", stop);
    };
    el.addEventListener("pointermove", move);
    el.addEventListener("pointerup", stop);
    el.addEventListener("pointercancel", stop);
  };

  const table = useTable({ features, columns: defs, data: rows });

  const tableRows = table.getRowModel().rows;
  const virtualizer = useVirtualizer({
    count: tableRows.length,
    getScrollElement: () => scrollRef.current,
    estimateSize: () => rowH,
    overscan: 12,
  });

  useEffect(() => {
    virtualizer.measure();
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [rowH]);

  useEffect(() => {
    scrollRef.current?.scrollTo({ top: 0 });
  }, [resetKey]);

  const headers = table.getHeaderGroups()[0]?.headers ?? [];
  // Key columns can stay in view while the rest scroll; each sits after the ones pinned before it.
  const pinned = useMemo(() => new Set(st.pinKeys ? columns.filter((c) => c.primary_key).map((c) => c.name) : []), [st.pinKeys, columns]);
  const pinLeft = (id: string) => {
    let left = numWidth;
    for (const h of headers) {
      if (h.id === id) return left;
      if (pinned.has(h.id)) left += widthOf(h.id, h.getSize());
    }
    return left;
  };
  const pinStyle = (id: string): React.CSSProperties => (pinned.has(id) ? { position: "sticky", left: pinLeft(id) } : {});
  const totalWidth = numWidth + headers.reduce((sum, h) => sum + widthOf(h.id, h.getSize()), 0);

  /**
   * Scroll just far enough that a cell is fully visible. The header sticks to the
   * top and the row-number column to the left, so both are kept clear of the cell.
   */
  const keepInView = (row: number, col: number) => {
    const el = scrollRef.current;
    if (!el) return;
    const top = HEAD_HEIGHT + row * rowH;
    if (top - HEAD_HEIGHT < el.scrollTop) el.scrollTop = top - HEAD_HEIGHT;
    else if (top + rowH > el.scrollTop + el.clientHeight) el.scrollTop = top + rowH - el.clientHeight;
    // Pinned key columns stay put, so a column that scrolls must clear them as well.
    if (pinned.has(headers[col].id)) return;
    const stuck = pinLeft("") ; // width of the row numbers plus every pinned column
    let left = numWidth;
    for (let i = 0; i < col; i++) left += widthOf(headers[i].id, headers[i].getSize());
    const width = widthOf(headers[col].id, headers[col].getSize());
    if (left - stuck < el.scrollLeft) el.scrollLeft = left - stuck;
    else if (left + width > el.scrollLeft + el.clientWidth) el.scrollLeft = left + width - el.clientWidth;
  };

  useEffect(() => {
    live.current.headerIds = headers.map((h) => h.id);
  });

  /** Open the editor on a cell, or over the whole selected block when the cell is part of one. */
  const startEdit = (row: number, col: number, typed?: string) => {
    const id = headers[col]?.id;
    if (!id || tooLongToEdit(row, col)) return;
    if (inRange(row, col) && range) setEditing({ row: range.r1, col: headers[range.c1].id, cells: rows[range.r1], span: range, typed });
    else setEditing({ row, col: id, cells: rows[row], typed });
  };

  /** A value whose bytes were not sent can be replaced by pasting or set to NULL, but not edited. */
  const tooLongToEdit = (row: number, col: number) => {
    const raw = rows[row]?.[columns.findIndex((c) => c.name === headers[col]?.id)];
    if (!isBinary(raw) || raw.$hex !== undefined) return false;
    flashNotice("This value is too large to edit here");
    return true;
  };

  const cellId = (row: number, col: number) => `cell-${row}-${col}`;

  /** Arrow keys, Home/End and PageUp/PageDown move between cells; Enter or F2 opens the cell to edit. */
  const onGridKey = (e: React.KeyboardEvent<HTMLDivElement>) => {
    // Keys typed in a cell's editor belong to the editor.
    if (e.target !== e.currentTarget || tableRows.length === 0 || headers.length === 0) return;
    const last = { row: tableRows.length - 1, col: headers.length - 1 };
    const at = active ?? { row: 0, col: 0 };
    if (asksForMenu(e)) {
      // The focus is on the grid, so the menu is asked of the active cell.
      e.preventDefault();
      const cell = document.getElementById(cellId(at.row, at.col));
      if (cell) openMenuOn(cell);
      return;
    }
    let next: { row: number; col: number };
    switch (e.key) {
      case "ArrowDown": next = { ...at, row: Math.min(last.row, at.row + 1) }; break;
      case "ArrowUp": next = { ...at, row: Math.max(0, at.row - 1) }; break;
      case "ArrowRight": next = { ...at, col: Math.min(last.col, at.col + 1) }; break;
      case "ArrowLeft": next = { ...at, col: Math.max(0, at.col - 1) }; break;
      case "PageDown": next = { ...at, row: Math.min(last.row, at.row + 10) }; break;
      case "PageUp": next = { ...at, row: Math.max(0, at.row - 10) }; break;
      case "Home": next = e.metaKey || e.ctrlKey ? { row: 0, col: 0 } : { ...at, col: 0 }; break;
      case "End": next = e.metaKey || e.ctrlKey ? last : { ...at, col: last.col }; break;
      case "Enter":
      case "F2": {
        const id = headers[at.col]?.id;
        if (edit && id && active && edit.rowState(at.row) !== "deleted") {
          e.preventDefault();
          if (e.shiftKey) {
            if (!tooLongToEdit(at.row, at.col)) setModal({ row: at.row, col: at.col, cells: rows[at.row] });
          }
          else startEdit(at.row, at.col);
        }
        return;
      }
      case "Escape":
        clearRange();
        return;
      default:
        // Typing on a picked cell, or a dragged block, starts editing it with what was typed.
        if (edit && active && e.key.length === 1 && !e.metaKey && !e.ctrlKey && !e.altKey && edit.rowState(at.row) !== "deleted" && headers[at.col]) {
          e.preventDefault();
          startEdit(at.row, at.col, e.key);
        }
        return;
    }
    e.preventDefault();
    clearRange();
    setActive(next);
    keepInView(next.row, next.col);
    const id = headers[next.col]?.id;
    const meta = id ? columns.find((c) => c.name === id) : undefined;
    if (meta) onSelectColumn(meta);
  };

  const jsonColumn = jsonView ? columns.findIndex((c) => c.name === jsonView.col) : -1;
  const jsonRaw = jsonView && jsonColumn >= 0 ? rows[jsonView.row]?.[jsonColumn] : undefined;
  const jsonValue = jsonView && jsonRaw !== undefined ? (edit ? edit.valueAt(jsonView.row, jsonView.col, jsonRaw) : jsonRaw) : undefined;

  const shownAt = (row: number, col: number): Cell | undefined => {
    const raw = rows[row]?.[col];
    if (raw === undefined) return undefined;
    return edit ? edit.valueAt(row, columns[col].name, raw) : raw;
  };
  const isDeleted = (row: number) => edit?.rowState(row) === "deleted";
  const blockOf = (row: number, col: number) => (inRange(row, col) && range ? range : null);
  const pickedRowList = () => {
    const sel = edit?.selection;
    if (!sel) return [];
    const lo = Math.min(sel.from, sel.to);
    return Array.from({ length: Math.max(sel.from, sel.to) - lo + 1 }, (_, i) => lo + i);
  };

  /** Put text into cells, from a starting cell or over a dragged block. */
  const pasteText = (text: string, at: { row: number; col: number }, block: Span | null) => {
    if (!edit) return;
    const plan = planPaste(text, at, block, { rows: rows.length, cols: columns.length }, isDeleted);
    for (const s of plan.sets) edit.commit(s.row, columns[s.col].name, s.text);
    setRange(null);
    flashNotice(plan.clipped > 0 ? `Pasted ${plan.sets.length} cells; ${plan.clipped} did not fit in the rows on screen` : `Pasted ${plan.sets.length} ${plan.sets.length === 1 ? "cell" : "cells"}`);
  };
  const pasteAsRows = (text: string) => {
    const made = planNewRows(text, columns.length);
    if (made.length === 0) return flashNotice("Nothing to paste");
    edit?.addRows(made);
    flashNotice(`Added ${made.length} ${made.length === 1 ? "row" : "rows"} to the pending changes`);
  };
  const setNull = (cells: Span) => {
    if (!edit) return;
    for (let r = cells.r1; r <= cells.r2; r++) {
      if (isDeleted(r)) continue;
      for (let c = cells.c1; c <= cells.c2; c++) if (!columns[c].not_null) edit.commit(r, columns[c].name, null);
    }
    setRange(null);
  };

  const openMenu = (e: React.MouseEvent, row: number, col: number) => {
    e.preventDefault();
    setActive({ row, col });
    onSelectColumn(columns[col]);
    // A right-click outside the dragged block lets go of it, as a left click does.
    const block = blockOf(row, col);
    if (!block) clearRange();
    setMenu({
      x: e.clientX,
      y: e.clientY,
      items: buildCellMenu({
        row,
        col,
        columns,
        valueAt: shownAt,
        rowCount: rows.length,
        block,
        pickedRows: pickedRowList(),
        editable: !!edit,
        isDeleted,
        driver,
        sqlTable,
        filled,
        actions: {
          viewJson: () => !tooLongToEdit(row, col) && setJsonView({ row, col: columns[col].name, cells: rows[row] }),
          followRef: follow?.has(columns[col].name) ? { label: follow.label(columns[col].name), run: () => follow.go(row, columns[col].name) } : undefined,
          referencing: referencing?.(row),
          editInModal: () => !tooLongToEdit(row, col) && setModal({ row, col, cells: rows[row] }),
          setNull,
          quickFilter: onQuickFilter,
          notify: flashNotice,
          pasteText: (t) => pasteText(t, { row, col }, block),
          pasteAsRows,
          addRow: () => edit?.addRow(),
          cloneRows: (r) => edit?.cloneRows(r),
          deleteRows: (r) => edit?.deleteRows(r),
        },
      }),
    });
  };

  return (
    <div className="grid-split">
    <div className="grid-scroll" ref={scrollRef}>
      <div
        className={"grid" + (st.zebra ? " zebra" : "") + (selecting ? " selecting" : "")}
        role="grid"
        ref={gridRef}
        tabIndex={0}
        aria-label="Table data"
        aria-activedescendant={active && !editing ? cellId(active.row, active.col) : undefined}
        onKeyDown={onGridKey}
        onCopy={(e) => {
          // The grid has no text selection of its own, so copy what the active cell or dragged block holds.
          if (!active || editing) return;
          e.preventDefault();
          e.clipboardData.setData("text/plain", cellsText({ valueAt: shownAt }, targetCells({ row: active.row, col: active.col, block: blockOf(active.row, active.col) })));
        }}
        onPaste={(e) => {
          if (!edit || !active || editing) return;
          e.preventDefault();
          pasteText(e.clipboardData.getData("text/plain"), active, blockOf(active.row, active.col));
        }}
        aria-rowcount={tableRows.length + 1}
        aria-colcount={headers.length + 1}
        style={{ width: totalWidth, ["--row-h" as string]: `${rowH}px` }}
      >
        <div className="grid-head" role="row">
          {showNumbers && (
            <div className="cell rownum head-cell" role="columnheader">
              #
            </div>
          )}
          {headers.map((h) => {
            const m = meta.get(h.id)!;
            const k = KINDS[m.kind];
            const dir = sort?.column === h.id ? sort.dir : null;
            return (
              <div
                key={h.id}
                role="columnheader"
                aria-sort={dir === "asc" ? "ascending" : dir === "desc" ? "descending" : "none"}
                className={"head-cell" + (selectedColumn === h.id ? " selected" : "") + (pinned.has(h.id) ? " pinned" : "")}
                style={{ width: widthOf(h.id, h.getSize()), position: "relative", ...pinStyle(h.id) }}
              >
                <button
                  type="button"
                  className={"sort-btn" + (k.right ? " right" : "") + (onSort ? "" : " static")}
                  aria-label={onSort ? `Sort by ${h.id}${dir ? `, currently ${dir === "asc" ? "ascending" : "descending"}` : ""}` : h.id}
                  title={`${k.label}${m.info.data_type ? ` · ${m.info.data_type}` : ""}`}
                  onClick={() => {
                    onSelectColumn(m.info);
                    onSort?.(h.id);
                  }}
                >
                  {st.typeIcons && <Icon d={k.path} size={12} color={k.color} width={1.8} />}
                  <span className="ellipsis">{h.id}</span>
                  {onSort && (
                    <span className={"sort-arrow" + (dir ? " on" : "")}>
                      <Icon d={dir === "desc" ? PATHS.sortDown : PATHS.sortUp} size={11} width={3} />
                    </span>
                  )}
                </button>
                <div
                  className="resize-handle"
                  role="separator"
                  aria-orientation="vertical"
                  aria-label={`Resize ${h.id}`}
                  title="Drag to resize, double-click to reset"
                  onPointerDown={(e) => startResize(e, h.id, widthOf(h.id, h.getSize()))}
                  onDoubleClick={() =>
                    setDragged((d) => {
                      const { [h.id]: _gone, ...rest } = d;
                      return rest;
                    })
                  }
                />
              </div>
            );
          })}
        </div>
        <div className="grid-body" role="rowgroup" style={{ height: virtualizer.getTotalSize() }}>
          {virtualizer.getVirtualItems().map((v) => {
            const row = tableRows[v.index];
            const state = edit?.rowState(v.index);
            const isNew = state === "new";
            return (
              <div
                key={row.id}
                role="row"
                aria-rowindex={v.index + 2}
                aria-selected={edit ? picked(v.index) : undefined}
                className={"grid-row" + (state === "deleted" ? " row-deleted" : "") + (isNew ? " row-new" : "") + (picked(v.index) && !range ? " row-selected" : "") + (v.index % 2 ? " odd" : "")}
                style={{ height: rowH, transform: `translateY(${v.start}px)` }}
                onMouseEnter={() => {
                  const d = drag.current;
                  if (!d || !edit) return;
                  d.moved = d.moved || v.index !== d.anchor;
                  edit.onSelect({ from: d.anchor, to: v.index });
                }}
              >
                {showNumbers && (
                <div
                  className={"cell rownum" + (edit ? " pickable" : "")}
                  role="rowheader"
                  title={edit ? "Click to select this row, or drag down to select several (⇧-click extends)" : undefined}
                  onMouseDown={
                    edit
                      ? (e) => {
                          if (e.button !== 0) return;
                          e.preventDefault();
                          setRange(null);
                          const sel = edit.selection;
                          const only = !!sel && sel.from === v.index && sel.to === v.index;
                          if (e.shiftKey && sel) {
                            drag.current = { anchor: sel.from, moved: true, wasOnly: false };
                            edit.onSelect({ from: sel.from, to: v.index });
                          } else {
                            drag.current = { anchor: v.index, moved: false, wasOnly: only };
                            edit.onSelect({ from: v.index, to: v.index });
                          }
                        }
                      : undefined
                  }
                >
                  {isNew ? "+" : st.rowNumbers ? offset + v.index + 1 : ""}
                </div>
                )}
                {row.getAllCells().map((cell, colIndex) => {
                  const m = meta.get(cell.column.id)!;
                  const k = KINDS[m.kind];
                  const raw = cell.getValue() as Cell;
                  const value = edit ? edit.valueAt(v.index, cell.column.id, raw) : raw;
                  const changed = edit?.isChanged(v.index, cell.column.id) ?? false;
                  const isEditing = editing?.row === v.index && editing.col === cell.column.id;
                  const width = widthOf(cell.column.id, cell.column.getSize());
                  if (isEditing) {
                    return (
                      <div key={cell.id} role="gridcell" className={"cell editing" + (k.right ? " right" : "")} style={{ width }}>
                        <CellEditor
                          initial={value === null || value === undefined ? "" : plainText(value)}
                          dataType={m.info.data_type}
                          typed={editing?.typed}
                          onCommit={(text) => {
                            const span = editing?.span;
                            if (span) {
                              // Every selected cell gets the value, except in rows marked for deletion.
                              for (let r = span.r1; r <= span.r2; r++) {
                                if (edit?.rowState(r) === "deleted") continue;
                                for (let c = span.c1; c <= span.c2; c++) edit?.commit(r, headers[c].id, text);
                              }
                              setRange(null);
                            } else edit?.commit(v.index, cell.column.id, text);
                            setEditing(null);
                            gridRef.current?.focus();
                          }}
                          onCancel={() => {
                            setEditing(null);
                            gridRef.current?.focus();
                          }}
                        />
                      </div>
                    );
                  }
                  return (
                    <div
                      key={cell.id}
                      id={cellId(v.index, colIndex)}
                      role="gridcell"
                      className={"cell" + (k.right ? " right" : "") + (changed && st.highlightEdited ? " cell-changed" : "") + (pinned.has(cell.column.id) ? " pinned" : "") + (active?.row === v.index && active.col === colIndex ? " active" : "") + (inRange(v.index, colIndex) ? " in-range" : "") + (follow?.has(cell.column.id) && value !== null && value !== undefined ? " fk-cell" : "")}
                      style={{ width, ...pinStyle(cell.column.id), color: value === null || value === undefined ? undefined : cellColor(m.kind, m.info) }}
                      onMouseDown={
                        edit
                          ? (e) => {
                              if (e.button !== 0) return;
                              // Stops the webview's own text selection from painting across other columns.
                              e.preventDefault();
                              window.getSelection()?.removeAllRanges();
                              gridRef.current?.focus();
                              cellDrag.current = { r: v.index, c: colIndex, moved: false };
                            }
                          : undefined
                      }
                      onMouseEnter={() => {
                        const d = cellDrag.current;
                        if (!d || !edit) return;
                        if (v.index !== d.r || colIndex !== d.c) d.moved = true;
                        if (!d.moved) return;
                        setSelecting(true);
                        setActive({ row: d.r, col: d.c });
                        setRange({ r1: Math.min(d.r, v.index), r2: Math.max(d.r, v.index), c1: Math.min(d.c, colIndex), c2: Math.max(d.c, colIndex) });
                        // Their rows are picked too, so the trash icon marks them for deletion.
                        edit.onSelect({ from: d.r, to: v.index });
                      }}
                      onClick={(e) => {
                        if ((e.metaKey || e.ctrlKey) && follow?.has(cell.column.id) && value !== null && value !== undefined) {
                          e.preventDefault();
                          follow.go(v.index, cell.column.id);
                          return;
                        }
                        setActive({ row: v.index, col: colIndex });
                        onSelectColumn(m.info);
                        // A click inside a selected block keeps it; anywhere else lets go of it.
                        if (!inRange(v.index, colIndex)) clearRange();
                        if (!st.doubleClickEdit && edit && state !== "deleted") startEdit(v.index, colIndex);
                      }}
                      onDoubleClick={st.doubleClickEdit && edit && state !== "deleted" ? () => startEdit(v.index, colIndex) : undefined}
                      onContextMenu={(e) => openMenu(e, v.index, colIndex)}
                      title={value === null ? "NULL" : value === undefined ? "Uses the column's default" : plainText(value) + (follow?.has(cell.column.id) ? `\n${isWindows() ? "Ctrl" : "⌘"}-click to open the referenced row` : "")}
                    >
                      {follow?.has(cell.column.id) && value !== null && value !== undefined && (
                        <button
                          type="button"
                          className="fk-arrow"
                          tabIndex={-1}
                          aria-label="Open the referenced row"
                          title={follow.label(cell.column.id)}
                          onMouseDown={(e) => e.stopPropagation()}
                          onClick={(e) => {
                            e.stopPropagation();
                            follow.go(v.index, cell.column.id);
                          }}
                          onDoubleClick={(e) => e.stopPropagation()}
                          onContextMenu={(e) => e.stopPropagation()}
                        >
                          <Icon d={PATHS.openRef} size={11} width={2.4} />
                        </button>
                      )}
                      {value === null ? <span className="null">{nullText}</span> : value === undefined ? <span className="null">DEFAULT</span> : cellText(value, m.kind, m.info, st)}
                    </div>
                  );
                })}
              </div>
            );
          })}
        </div>
      </div>
    </div>
    {jsonView && jsonValue !== undefined && (
      <JsonPanel
        key={`${jsonView.row}:${jsonView.col}`}
        title={jsonView.col}
        subtitle={`Row ${offset + jsonView.row + 1} · ${columns[jsonColumn].data_type}`}
        value={jsonValue === null ? null : String(jsonValue)}
        canEdit={!!edit && edit.rowState(jsonView.row) !== "deleted"}
        onApply={(text) => edit?.commit(jsonView.row, jsonView.col, text)}
        onClose={() => {
          setJsonView(null);
          gridRef.current?.focus();
        }}
      />
    )}
    {menu && <ContextMenu x={menu.x} y={menu.y} items={menu.items} onClose={() => setMenu(null)} />}
    {notice && (
      <div className="grid-toast" role="status">
        {notice}
      </div>
    )}
    {modal && columns[modal.col] && (
      <CellModal
        column={columns[modal.col].name}
        type={columns[modal.col].data_type}
        value={(() => {
          const v = shownAt(modal.row, modal.col);
          return v === null || v === undefined ? null : plainText(v);
        })()}
        onSave={(text) => {
          edit?.commit(modal.row, columns[modal.col].name, text);
          setModal(null);
          gridRef.current?.focus();
        }}
        onClose={() => {
          setModal(null);
          gridRef.current?.focus();
        }}
      />
    )}
    </div>
  );
}
