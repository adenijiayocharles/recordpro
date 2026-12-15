import { useCallback, useEffect, useState } from "react";
import { DataGrid } from "./DataGrid";
import { Icon, PATHS } from "./Icon";
import { api, errorMessage, type ColumnInfo, type Page, type Sort, type TableInfo } from "../lib/api";
import { describeColumn } from "../lib/columnKind";
import type { Conn, Status } from "../lib/types";

export const PAGE_SIZE = 500;

interface Props {
  conn: Conn;
  schema: string;
  table: TableInfo;
  /** Only the visible tab reports to the status bar. */
  active: boolean;
  onStatus: (status: Status) => void;
}

const fmt = (n: number) => n.toLocaleString("en-US");

export function TableView({ conn, schema, table, active, onStatus }: Props) {
  const [sort, setSort] = useState<Sort | null>(null);
  const [pageIndex, setPageIndex] = useState(0);
  const [page, setPage] = useState<Page | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [loading, setLoading] = useState(true);
  const [reloads, setReloads] = useState(0);
  const [selected, setSelected] = useState<ColumnInfo | null>(null);

  const offset = pageIndex * PAGE_SIZE;

  useEffect(() => {
    let current = true;
    setLoading(true);
    api
      .tablePage(conn.id, schema, table.name, sort, offset, PAGE_SIZE)
      .then((p) => {
        if (!current) return;
        setPage(p);
        setError(null);
        // Rows can disappear between visits; land on the last page that exists.
        if (p.rows.length === 0 && p.total > 0 && pageIndex > 0) {
          setPageIndex(Math.max(0, Math.ceil(p.total / PAGE_SIZE) - 1));
        }
      })
      .catch((e) => current && setError(errorMessage(e)))
      .finally(() => current && setLoading(false));
    return () => {
      current = false;
    };
  }, [conn.id, schema, table.name, sort, offset, reloads, pageIndex]);

  const total = page?.total ?? 0;
  const shown = page?.rows.length ?? 0;
  const from = shown === 0 ? 0 : offset + 1;
  const to = offset + shown;
  const lastPage = Math.max(0, Math.ceil(total / PAGE_SIZE) - 1);

  useEffect(() => {
    if (!active) return;
    onStatus({
      rows: page ? `${fmt(shown)} of ${fmt(total)} rows loaded` : undefined,
      column: selected ? describeColumn(selected) : undefined,
    });
  }, [active, onStatus, page, shown, total, selected]);

  // Click cycles a column: ascending, then descending, then back to table order.
  const cycleSort = useCallback((column: string) => {
    setPageIndex(0);
    setSort((s) => {
      if (!s || s.column !== column) return { column, dir: "asc" };
      return s.dir === "asc" ? { column, dir: "desc" } : null;
    });
  }, []);

  return (
    <div className="table-view">
      <div className="toolbar">
        <h1 className="table-title">{table.name}</h1>
        <div className="segmented" role="tablist" aria-label="Table view">
          <span role="tab" aria-selected="true" className="seg active">
            Data
          </span>
          <span role="tab" aria-selected="false" aria-disabled="true" className="seg" title="Not built yet">
            Structure
          </span>
          <span role="tab" aria-selected="false" aria-disabled="true" className="seg" title="Not built yet">
            DDL
          </span>
        </div>
        <div className="pager">
          <button type="button" aria-label="Previous page" disabled={pageIndex === 0} onClick={() => setPageIndex((i) => i - 1)}>
            <Icon d={PATHS.prev} size={14} />
          </button>
          <span className="pager-text" aria-live="polite">
            {page ? (total === 0 ? "0 rows" : `${fmt(from)}–${fmt(to)} of ${fmt(total)}`) : "…"}
          </span>
          <button type="button" aria-label="Next page" disabled={pageIndex >= lastPage} onClick={() => setPageIndex((i) => i + 1)}>
            <Icon d={PATHS.next} size={14} />
          </button>
        </div>
        <button type="button" className="icon-btn bordered" aria-label="Reload" onClick={() => setReloads((n) => n + 1)}>
          <Icon d={PATHS.reload} size={15} />
        </button>
      </div>

      <div className="orderbar">
        <label className="order-field">
          <span className="kw">ORDER BY</span>
          <input
            type="text"
            readOnly
            aria-label="Order by"
            value={sort ? `${sort.column} ${sort.dir.toUpperCase()}` : ""}
            placeholder="Click a column header to sort"
          />
        </label>
      </div>

      {error ? (
        <div className="grid-message error" role="alert">
          <strong>Could not load {table.name}</strong>
          <span>{error}</span>
          <button type="button" className="btn" onClick={() => setReloads((n) => n + 1)}>
            Try again
          </button>
        </div>
      ) : (
        <div className={"grid-wrap" + (loading ? " loading" : "")} aria-busy={loading} style={{ position: "relative" }}>
          {page && page.total === 0 && (
            <p className="results-empty overlay-note">
              {table.name} has no rows.
            </p>
          )}
          {page && (
            <DataGrid
              columns={table.columns}
              rows={page.rows}
              offset={offset}
              sort={sort}
              onSort={cycleSort}
              selectedColumn={selected?.name ?? null}
              onSelectColumn={setSelected}
              resetKey={`${conn.id}/${schema}/${table.name}/${offset}/${sort?.column}/${sort?.dir}`}
            />
          )}
        </div>
      )}
    </div>
  );
}
