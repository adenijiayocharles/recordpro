import { fromPickerValue, pickerKind, toPickerValue } from "../lib/datePick";
import { DatePicker } from "./DatePicker";
import { useEffect, useMemo, useRef, useState } from "react";
import { columnSizingFeature, createColumnHelper, tableFeatures, useTable } from "@tanstack/react-table";
import { useVirtualizer } from "@tanstack/react-virtual";
import { Icon, PATHS } from "./Icon";
import { useSettings, type Settings } from "../lib/settings";
import { convertZone, cutText, formatBinary, formatBool, formatDateTime, formatNumber } from "../lib/format";
import { KINDS, MIN_COLUMN_WIDTH, columnWidth, kindOf, type Kind } from "../lib/columnKind";
import type { Cell, ColumnInfo, Sort } from "../lib/api";

const ROW_HEIGHTS = { compact: 24, normal: 29, tall: 36 } as const;
const NUM_WIDTH = 64;
/** Height of the sticky header row (34px in styles.css). */
const HEAD_HEIGHT = 34;

/** The text a cell shows. Only display changes: edits, exports and the tooltip use the real value. */
function display(value: Cell, kind: Kind, info: ColumnInfo, s: Settings): string {
  if (/bool/i.test(info.data_type) || typeof value === "boolean") {
    const b = formatBool(value, s.boolAs);
    if (b !== null) return b;
  }
  let text = String(value);
  if (typeof value === "string" && /bytea/i.test(info.data_type)) text = formatBinary(value, s.binaryAs);
  else if (kind === "time" && typeof value === "string") text = formatDateTime(convertZone(value, s.timeZone), s.dateFormat, s.timeFormat);
  else if ((kind === "int" || kind === "money") && s.numberFormat !== "raw" || s.decimals >= 0 && kind === "money") {
    if (kind === "int") text = formatNumber(value as string | number, s.numberFormat, -1);
    else if (kind === "money") {
      // Money keeps at least two decimals unless a number of places is chosen.
      const frac = /\.(\d+)$/.exec(String(value))?.[1].length ?? 0;
      text = formatNumber(value as string | number, s.numberFormat, s.decimals >= 0 ? s.decimals : frac < 2 ? 2 : -1);
    }
  }
  return cutText(text, s.cutoff);
}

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
}

export function DataGrid({ columns, rows, offset, sort = null, onSort, selectedColumn, onSelectColumn, resetKey, edit }: Props) {
  const st = useSettings();
  const { nullText } = st;
  const rowH = ROW_HEIGHTS[st.rowHeight];
  const showNumbers = st.rowNumbers || !!edit;
  const numWidth = showNumbers ? NUM_WIDTH : 0;
  const scrollRef = useRef<HTMLDivElement>(null);
  type Span = { r1: number; c1: number; r2: number; c2: number };
  // `span` is set when the editor was opened over several selected cells: its value goes to all of them.
  const [editing, setEditing] = useState<{ row: number; col: string; span?: Span; typed?: string } | null>(null);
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
  const live = useRef({ range, doubleClick: st.doubleClickEdit, headerIds: [] as string[] });
  useEffect(() => {
    editRef.current = edit;
    live.current = { range, doubleClick: st.doubleClickEdit, headerIds: live.current.headerIds };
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
      if (c?.moved && r && editRef.current && !doubleClick && headerIds[r.c1]) setEditing({ row: r.r1, col: headerIds[r.c1], span: r });
    };
    window.addEventListener("mouseup", up);
    return () => window.removeEventListener("mouseup", up);
  }, []);
  const picked = (row: number) => !!edit?.selection && row >= Math.min(edit.selection.from, edit.selection.to) && row <= Math.max(edit.selection.from, edit.selection.to);
  const [active, setActive] = useState<{ row: number; col: number } | null>(null);
  const gridRef = useRef<HTMLDivElement>(null);
  useEffect(() => {
    setEditing(null);
    setActive(null);
  }, [resetKey, columns]);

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
    if (!id) return;
    if (inRange(row, col) && range) setEditing({ row: range.r1, col: headers[range.c1].id, span: range, typed });
    else setEditing({ row, col: id, typed });
  };

  const cellId = (row: number, col: number) => `cell-${row}-${col}`;

  /** Arrow keys, Home/End and PageUp/PageDown move between cells; Enter or F2 opens the cell to edit. */
  const onGridKey = (e: React.KeyboardEvent<HTMLDivElement>) => {
    // Keys typed in a cell's editor belong to the editor.
    if (e.target !== e.currentTarget || tableRows.length === 0 || headers.length === 0) return;
    const last = { row: tableRows.length - 1, col: headers.length - 1 };
    const at = active ?? { row: 0, col: 0 };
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
          startEdit(at.row, at.col);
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

  return (
    <div className="grid-scroll" ref={scrollRef}>
      <div
        className={"grid" + (st.zebra ? " zebra" : "") + (selecting ? " selecting" : "")}
        role="grid"
        ref={gridRef}
        tabIndex={0}
        aria-label="Table data"
        aria-activedescendant={active && !editing ? cellId(active.row, active.col) : undefined}
        onKeyDown={onGridKey}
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
                      <div key={cell.id} role="gridcell" className="cell editing" style={{ width }}>
                        <CellEditor
                          initial={value === null || value === undefined ? "" : String(value)}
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
                      className={"cell" + (k.right ? " right" : "") + (changed && st.highlightEdited ? " cell-changed" : "") + (pinned.has(cell.column.id) ? " pinned" : "") + (active?.row === v.index && active.col === colIndex ? " active" : "") + (inRange(v.index, colIndex) ? " in-range" : "")}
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
                      onClick={() => {
                        setActive({ row: v.index, col: colIndex });
                        onSelectColumn(m.info);
                        // A click inside a selected block keeps it; anywhere else lets go of it.
                        if (!inRange(v.index, colIndex)) clearRange();
                        if (!st.doubleClickEdit && edit && state !== "deleted") startEdit(v.index, colIndex);
                      }}
                      onDoubleClick={st.doubleClickEdit && edit && state !== "deleted" ? () => startEdit(v.index, colIndex) : undefined}
                      title={value === null ? "NULL" : value === undefined ? "Uses the column's default" : String(value)}
                    >
                      {value === null ? <span className="null">{nullText}</span> : value === undefined ? <span className="null">DEFAULT</span> : display(value, m.kind, m.info, st)}
                    </div>
                  );
                })}
              </div>
            );
          })}
        </div>
      </div>
    </div>
  );
}

function cellColor(kind: Kind, info: ColumnInfo): string {
  if (kind === "int") return "var(--k-ff9e64)";
  if (kind === "money") return "var(--text)";
  if (info.primary_key || info.name === "name") return "var(--text)";
  return "var(--text-2)";
}

/** One cell's text box. Enter or leaving it keeps the value, Escape drops it. */
function CellEditor({ initial, dataType, typed, onCommit, onCancel }: { initial: string; dataType: string; typed?: string; onCommit: (text: string | null) => void; onCancel: () => void }) {
  // Started by typing: the typed character replaces the old value, and typing carries on after it.
  const [text, setText] = useState(typed ?? initial);
  const done = useRef(false);
  const [box, setBox] = useState<HTMLInputElement | null>(null);
  const pickerRef = useRef<HTMLDivElement>(null);
  // Date and time columns open a calendar; the text box stays, so odd values can still be typed.
  const kind = pickerKind(dataType);
  const [open, setOpen] = useState(kind !== null);
  const finish = (value: string | null) => {
    if (done.current) return;
    done.current = true;
    onCommit(value);
  };
  const picked = kind ? (toPickerValue(text, kind) ?? "") : "";
  return (
    <>
      <input
        ref={setBox}
        className="cell-input mono"
        autoFocus
        aria-label="Cell value"
        value={text}
        onFocus={(e) => (typed === undefined ? e.currentTarget.select() : e.currentTarget.setSelectionRange(e.currentTarget.value.length, e.currentTarget.value.length))}
        onChange={(e) => setText(e.target.value)}
        // Clicking the box again brings the calendar back if it was closed.
        onClick={() => kind && setOpen(true)}
        // Clicking inside the calendar moves focus there; that is not the end of the edit.
        onBlur={(e) => !pickerRef.current?.contains(e.relatedTarget as Node | null) && finish(text)}
        onKeyDown={(e) => {
          if (e.key === "Enter") finish(text);
          if (e.key === "Escape") {
            done.current = true;
            onCancel();
          }
          if (e.key === "ArrowDown" && kind) setOpen(true);
        }}
      />
      <button type="button" className="cell-null" title="Set to NULL" onMouseDown={(e) => (e.preventDefault(), finish(null))}>
        NULL
      </button>
      {kind && open && (
        <DatePicker
          ref={pickerRef}
          kind={kind}
          value={picked}
          anchor={box}
          onChange={(v) => setText(fromPickerValue(v, kind, initial))}
          onDone={(v) => finish(v === undefined ? text : fromPickerValue(v, kind, initial))}
          onClose={() => setOpen(false)}
        />
      )}
    </>
  );
}
