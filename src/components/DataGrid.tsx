import { useEffect, useMemo, useRef, useState } from "react";
import { columnSizingFeature, createColumnHelper, tableFeatures, useTable } from "@tanstack/react-table";
import { useVirtualizer } from "@tanstack/react-virtual";
import { Icon, PATHS } from "./Icon";
import { KINDS, MIN_COLUMN_WIDTH, columnWidth, formatCell, kindOf, type Kind } from "../lib/columnKind";
import type { Cell, ColumnInfo, Sort } from "../lib/api";

const ROW_HEIGHT = 29;
const NUM_WIDTH = 64;

interface Meta {
  kind: Kind;
  info: ColumnInfo;
}

// Sorting is done by the database (only one page is ever in memory), so the
// grid registers sizing only and shows whatever sort it is given.
const features = tableFeatures({ columnSizingFeature });
const helper = createColumnHelper<typeof features, Cell[]>();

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
}

export function DataGrid({ columns, rows, offset, sort = null, onSort, selectedColumn, onSelectColumn, resetKey }: Props) {
  const scrollRef = useRef<HTMLDivElement>(null);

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
            size: columnWidth(info.name, meta.get(info.name)!.kind),
          }),
        ),
      ),
    [columns, meta],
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
    estimateSize: () => ROW_HEIGHT,
    overscan: 12,
  });

  useEffect(() => {
    scrollRef.current?.scrollTo({ top: 0 });
  }, [resetKey]);

  const headers = table.getHeaderGroups()[0]?.headers ?? [];
  const totalWidth = NUM_WIDTH + headers.reduce((sum, h) => sum + widthOf(h.id, h.getSize()), 0);

  return (
    <div className="grid-scroll" ref={scrollRef}>
      <div
        className="grid"
        role="grid"
        aria-rowcount={tableRows.length + 1}
        aria-colcount={headers.length + 1}
        style={{ width: totalWidth }}
      >
        <div className="grid-head" role="row">
          <div className="cell rownum head-cell" role="columnheader">
            #
          </div>
          {headers.map((h) => {
            const m = meta.get(h.id)!;
            const k = KINDS[m.kind];
            const dir = sort?.column === h.id ? sort.dir : null;
            return (
              <div
                key={h.id}
                role="columnheader"
                aria-sort={dir === "asc" ? "ascending" : dir === "desc" ? "descending" : "none"}
                className={"head-cell" + (selectedColumn === h.id ? " selected" : "")}
                style={{ width: widthOf(h.id, h.getSize()), position: "relative" }}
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
                  <Icon d={k.path} size={12} color={k.color} width={1.8} />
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
            return (
              <div
                key={row.id}
                role="row"
                aria-rowindex={v.index + 2}
                className="grid-row"
                style={{ height: ROW_HEIGHT, transform: `translateY(${v.start}px)` }}
              >
                <div className="cell rownum" role="rowheader">
                  {offset + v.index + 1}
                </div>
                {row.getAllCells().map((cell) => {
                  const m = meta.get(cell.column.id)!;
                  const k = KINDS[m.kind];
                  const value = cell.getValue() as Cell;
                  return (
                    <div
                      key={cell.id}
                      role="gridcell"
                      className={"cell" + (k.right ? " right" : "")}
                      style={{ width: widthOf(cell.column.id, cell.column.getSize()), color: value === null ? undefined : cellColor(m.kind, m.info) }}
                      onClick={() => onSelectColumn(m.info)}
                      title={value === null ? "NULL" : String(value)}
                    >
                      {value === null ? <span className="null">NULL</span> : formatCell(value, m.kind)}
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
  if (kind === "int") return "#FF9E64";
  if (kind === "money") return "var(--text)";
  if (info.primary_key || info.name === "name") return "var(--text)";
  return "var(--text-2)";
}
