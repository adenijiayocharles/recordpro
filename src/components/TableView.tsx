import { useCallback, useEffect, useState } from "react";
import { DataGrid } from "./DataGrid";
import { Icon, PATHS } from "./Icon";
import { api, errorMessage, type ColumnInfo, type Page, type Sort, type Change, type TableDetail, type TableInfo } from "../lib/api";
import { describeColumn } from "../lib/columnKind";
import { DdlView } from "./DdlView";
import { StructureView } from "./StructureView";
import { AddColumnDialog } from "./AddColumnDialog";
import { AddIndexDialog } from "./AddIndexDialog";
import { ReviewChangesDialog } from "./ReviewChangesDialog";
import { ColumnEditDialog } from "./ColumnEditDialog";
import type { RowAction } from "./StructureView";
import type { Conn, Status, TableViewMode } from "../lib/types";

export const PAGE_SIZE = 500;

interface Props {
  conn: Conn;
  schema: string;
  table: TableInfo;
  /** Only the visible tab reports to the status bar. */
  active: boolean;
  onStatus: (status: Status) => void;
  view: TableViewMode;
  onView: (view: TableViewMode) => void;
  onOpenInEditor: (sql: string) => void;
  /** The table changed in the database: reload the explorer. */
  onSchemaChanged: () => void;
}

const fmt = (n: number) => n.toLocaleString("en-US");

export function TableView({ conn, schema, table, active, onStatus, view, onView, onOpenInEditor, onSchemaChanged }: Props) {
  const [sort, setSort] = useState<Sort | null>(null);
  const [pageIndex, setPageIndex] = useState(0);
  const [page, setPage] = useState<Page | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [loading, setLoading] = useState(true);
  const [reloads, setReloads] = useState(0);
  const [selected, setSelected] = useState<ColumnInfo | null>(null);
  const [detail, setDetail] = useState<TableDetail | null>(null);
  const [ddl, setDdl] = useState<string | null>(null);
  const [copied, setCopied] = useState(false);
  const [pending, setPending] = useState<Change[]>([]);
  const [dialog, setDialog] = useState<"column" | "index" | "review" | null>(null);
  const [edit, setEdit] = useState<{ mode: "rename" | "type"; column: string } | null>(null);
  const queue = (c: Change) => setPending((p) => [...p, c]);
  const onRowAction = (a: RowAction) => {
    if (a.kind === "rename" || a.kind === "type") setEdit({ mode: a.kind, column: a.column });
    else if (a.kind === "drop_column") queue({ kind: "drop_column", name: a.column });
    else if (a.kind === "drop_index") queue({ kind: "drop_index", name: a.name });
  };
  const [pendingSql, setPendingSql] = useState<string[]>([]);
  const [pendingProblem, setPendingProblem] = useState<string | null>(null);

  const offset = pageIndex * PAGE_SIZE;

  // The backend's own SQL for what is pending, shown in the Structure side panel.
  useEffect(() => {
    if (pending.length === 0) {
      setPendingSql([]);
      setPendingProblem(null);
      return;
    }
    let current = true;
    api
      .previewChanges(conn.id, schema, table.name, pending)
      .then((p) => current && (setPendingSql(p.map((s) => s.sql + ";")), setPendingProblem(null)))
      .catch((e) => current && (setPendingSql([]), setPendingProblem(errorMessage(e))));
    return () => {
      current = false;
    };
  }, [conn.id, schema, table.name, pending]);

  useEffect(() => {
    if (view !== "data") return;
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
  }, [conn.id, schema, table.name, sort, offset, reloads, pageIndex, view]);

  const total = page?.total ?? 0;
  const shown = page?.rows.length ?? 0;
  const from = shown === 0 ? 0 : offset + 1;
  const to = offset + shown;
  const lastPage = Math.max(0, Math.ceil(total / PAGE_SIZE) - 1);

  useEffect(() => {
    if (!active) return;
    if (view === "structure") {
      onStatus({
        rows: detail
          ? `${detail.columns.length} columns · ${detail.indexes.length} ${detail.indexes.length === 1 ? "index" : "indexes"} · ${detail.checks.length} check${detail.checks.length === 1 ? "" : "s"}`
          : undefined,
      });
    } else if (view === "ddl") {
      onStatus({ rows: ddl ? `${ddl.split("\n").length} lines · read-only` : undefined });
    } else {
      onStatus({
        rows: page ? `${fmt(shown)} of ${fmt(total)} rows loaded` : undefined,
        column: selected ? describeColumn(selected) : undefined,
      });
    }
  }, [active, onStatus, page, shown, total, selected, view, detail, ddl]);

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
        <h1 className="table-title">{schema}.{table.name}</h1>
        <div className="segmented" role="tablist" aria-label="Table view">
          {(["data", "structure", "ddl"] as const).map((v) => (
            <button key={v} type="button" role="tab" aria-selected={view === v} className={"seg" + (view === v ? " active" : "")} onClick={() => onView(v)}>
              {v === "data" ? "Data" : v === "structure" ? "Structure" : "DDL"}
            </button>
          ))}
        </div>
        {view === "data" && (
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
        )}
        <button type="button" className="icon-btn bordered" aria-label="Reload" onClick={() => setReloads((n) => n + 1)}>
          <Icon d={PATHS.reload} size={15} />
        </button>
        {view === "ddl" && (
          <>
            <div className="toolbar-gap" />
            <button
              type="button"
              className="btn small"
              disabled={!ddl}
              onClick={async () => {
                if (!ddl) return;
                try {
                  await navigator.clipboard.writeText(ddl);
                  setCopied(true);
                  setTimeout(() => setCopied(false), 1500);
                } catch {
                  /* the clipboard can be unavailable; nothing else to do */
                }
              }}
            >
              {copied ? "Copied" : "Copy"}
            </button>
            <button type="button" className="btn small" disabled title="Saving to a file arrives with Export">
              Save as .sql
            </button>
            <button type="button" className="btn small primary-lite" disabled={!ddl} onClick={() => ddl && onOpenInEditor(ddl)}>
              Open in editor
            </button>
          </>
        )}
        {view === "structure" && (
          <>
            <div className="toolbar-gap" />
            <button type="button" className="btn small" disabled={!detail || detail.kind === "view"} title={detail?.kind === "view" ? "Views cannot be changed here" : undefined} onClick={() => setDialog("column")}>
              <Icon d={PATHS.plus} size={13} width={2.5} /> Add column
            </button>
            <button type="button" className="btn small" disabled={!detail || detail.kind === "view"} title={detail?.kind === "view" ? "Views cannot be changed here" : undefined} onClick={() => setDialog("index")}>
              Add index
            </button>
            <button type="button" className="btn small primary-lite" disabled={pending.length === 0} title={pending.length === 0 ? "Add a column or an index first" : undefined} onClick={() => setDialog("review")}>
              Review &amp; apply{pending.length > 0 ? ` (${pending.length})` : ""}
            </button>
          </>
        )}
      </div>

      {view === "structure" ? (
        <StructureView conn={conn} schema={schema} table={table.name} reloads={reloads} onLoaded={setDetail} pending={pending} pendingSql={pendingSql} pendingProblem={pendingProblem} onDiscard={() => setPending([])} onAction={detail && detail.kind !== "view" && !conn.config.advanced.read_only ? onRowAction : null} canChangeType={conn.config.driver === "postgres"} />
      ) : view === "ddl" ? (
        <DdlView conn={conn} schema={schema} table={table.name} reloads={reloads} onLoaded={setDdl} />
      ) : (
        <>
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
        </>
      )}
      {dialog === "column" && detail && (
        <AddColumnDialog
          conn={conn}
          schema={schema}
          table={table.name}
          existingColumns={detail.columns.map((c) => c.name)}
          pending={pending}
          onCancel={() => setDialog(null)}
          onAdd={(c) => (setPending((p) => [...p, c]), setDialog(null))}
        />
      )}
      {dialog === "index" && detail && (
        <AddIndexDialog
          conn={conn}
          schema={schema}
          table={table.name}
          existingColumns={detail.columns.map((c) => c.name)}
          pending={pending}
          onCancel={() => setDialog(null)}
          onAdd={(c) => (setPending((p) => [...p, c]), setDialog(null))}
        />
      )}
      {edit && detail && (
        <ColumnEditDialog
          mode={edit.mode}
          column={edit.column}
          currentType={detail.columns.find((c) => c.name === edit.column)?.data_type ?? ""}
          onCancel={() => setEdit(null)}
          onAdd={(c) => (queue(c), setEdit(null))}
        />
      )}
      {dialog === "review" && (
        <ReviewChangesDialog
          conn={conn}
          schema={schema}
          table={table.name}
          changes={pending}
          onBack={() => setDialog(null)}
          onApplied={(applied) => {
            // Drop what is now in the database; keep what was left out or did not run.
            setPending((p) => p.filter((c) => !applied.includes(c)));
            setReloads((n) => n + 1);
            onSchemaChanged();
            if (applied.length === pending.length) setDialog(null);
          }}
        />
      )}
    </div>
  );
}
