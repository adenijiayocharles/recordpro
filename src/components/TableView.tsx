import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import { DataGrid, type GridEdit } from "./DataGrid";
import { Icon, PATHS } from "./Icon";
import { api, errorMessage, type Cell, type ColumnInfo, type Page, type Sort, type Change, type RowEdit, type TableDetail, type TableInfo, type Value } from "../lib/api";
import { addInsert, cellText, editCell, editInsertCell, insertsOf, keyOf, removeInsert, setDeleted, summarizeEdit } from "../lib/edits";
import { badge as changeBadge, summarize as summarizeChange } from "../lib/changes";
import { describeColumn } from "../lib/columnKind";
import { DdlView } from "./DdlView";
import { StructureView } from "./StructureView";
import { AddColumnDialog } from "./AddColumnDialog";
import { AddIndexDialog } from "./AddIndexDialog";
import { ReviewChangesDialog, type ReviewSource } from "./ReviewChangesDialog";
import { ColumnEditDialog } from "./ColumnEditDialog";
import type { RowAction } from "./StructureView";
import { save } from "@tauri-apps/plugin-dialog";
import type { Conn, Status, TableViewMode } from "../lib/types";
import { Button } from "./ui";
import { ConditionInput } from "./ConditionInput";
import { formatOrderBy, parseOrderBy } from "../lib/orderBy";
import { ConfirmDialog } from "./ConfirmDialog";
import { getSettings } from "../lib/settings";
import { copyText } from "../lib/clipboard";
import { useFlash } from "../lib/useFlash";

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
  /** Changes when rows were added from outside (an import): reload them. */
  externalReload: number;
}

const fmt = (n: number) => n.toLocaleString("en-US");

export function TableView({ conn, schema, table, active, onStatus, view, onView, onOpenInEditor, onSchemaChanged, externalReload }: Props) {
  const [sort, setSort] = useState<Sort | null>(null);
  const [pageIndex, setPageIndex] = useState(0);
  const [page, setPage] = useState<Page | null>(null);
  const [error, setError] = useState<string | null>(null);
  // A condition typed above the grid (the part after WHERE). `filter` is the one in force.
  const [filterDraft, setFilterDraft] = useState("");
  const [filter, setFilter] = useState("");
  const [filterError, setFilterError] = useState<string | null>(null);
  // The ORDER BY box can be typed in as well as set by clicking a column header.
  const [orderDraft, setOrderDraft] = useState("");
  const [orderError, setOrderError] = useState<string | null>(null);
  useEffect(() => {
    setOrderDraft(formatOrderBy(sort));
    setOrderError(null);
  }, [sort]);
  const [loading, setLoading] = useState(true);
  const [reloads, setReloads] = useState(0);
  const [selected, setSelected] = useState<ColumnInfo | null>(null);
  const [detail, setDetail] = useState<TableDetail | null>(null);
  const [ddl, setDdl] = useState<string | null>(null);
  const [copied, flashCopy] = useFlash<"Copied" | "Copy failed">();
  // Why the keys could not be read, shown instead of a loading message that would never end.
  const [detailError, setDetailError] = useState<string | null>(null);
  const [pending, setPending] = useState<Change[]>([]);
  const [dialog, setDialog] = useState<"column" | "index" | "review" | "review-rows" | null>(null);
  // Pending row edits, from the data grid.
  const [rowEdits, setRowEdits] = useState<RowEdit[]>([]);
  const counted = useRef<{ key: string; total: number } | null>(null);
  const [picked, setPicked] = useState<{ from: number; to: number } | null>(null);
  const [confirmingDelete, setConfirmingDelete] = useState(false);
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

  useEffect(() => {
    if (externalReload > 0) setReloads((n) => n + 1);
  }, [externalReload]);

  const schemaSource = useMemo<ReviewSource<Change>>(
    () => ({
      noun: "change",
      preview: (items) => api.previewChanges(conn.id, schema, table.name, items),
      apply: (items, oneTx, confirm) => api.applyChanges(conn.id, schema, table.name, items, oneTx, confirm),
      summarize: summarizeChange,
      badge: changeBadge,
    }),
    [conn.id, schema, table.name],
  );
  const rowSource = useMemo<ReviewSource<RowEdit>>(
    () => ({
      noun: "edit",
      preview: (items) => api.previewEdits(conn.id, schema, table.name, items),
      apply: (items, oneTx) => api.applyEdits(conn.id, schema, table.name, items, oneTx),
      summarize: summarizeEdit,
      badge: (e) => (e.kind === "update" ? { text: "UPDATE", tone: "blue" } : e.kind === "insert" ? { text: "INSERT", tone: "green" } : { text: "DELETE", tone: "red" }),
      currentRows: (items) => api.editCurrentRows(conn.id, schema, table.name, items),
    }),
    [conn.id, schema, table.name],
  );

  // Row editing needs the table's primary key, which the grid's own columns do not carry.
  useEffect(() => {
    if (view !== "data") return;
    let live = true;
    api
      .tableDetail(conn.id, schema, table.name)
      .then((d) => live && (setDetail(d), setDetailError(null)))
      .catch((e) => live && setDetailError(errorMessage(e)));
    return () => {
      live = false;
    };
  }, [conn.id, schema, table.name, view, reloads]);

  const pkColumns = useMemo(() => detail?.columns.filter((c) => c.keys.includes("PK")).map((c) => c.name) ?? [], [detail]);
  const readOnly = conn.config.advanced.read_only;
  const whyNotEditable = !detail
    ? detailError
      ? `Could not read the table's keys: ${detailError}`
      : "Loading the table's keys"
    : detail.kind === "view"
      ? "Views cannot be edited"
      : readOnly
        ? "This data source is read-only"
        : pkColumns.length === 0
          ? "Rows can only be edited in tables with a primary key"
          : null;
  const canEditRows = whyNotEditable === null;

  const loaded = useMemo(() => page?.rows ?? [], [page]);
  const inserts = useMemo(() => insertsOf(rowEdits), [rowEdits]);
  const gridRows: Cell[][] = useMemo(() => [...loaded, ...inserts.map(() => table.columns.map(() => null as Cell))], [loaded, inserts, table.columns]);
  const keyAt = useCallback(
    (row: number): Value[] => pkColumns.map((c) => ({ column: c, value: cellText(loaded[row]?.[table.columns.findIndex((x) => x.name === c)] ?? null) })),
    [loaded, pkColumns, table.columns],
  );
  const gridEdit: GridEdit | undefined = useMemo(() => {
    if (!canEditRows) return undefined;
    const updates = new Map<string, Extract<RowEdit, { kind: "update" }>>();
    const deletes = new Set<string>();
    for (const e of rowEdits) {
      if (e.kind === "update") updates.set(keyOf(e.key), e);
      else if (e.kind === "delete") deletes.add(keyOf(e.key));
    }
    const isNew = (row: number) => row >= loaded.length;
    return {
      loadedCount: loaded.length,
      valueAt: (row, column, raw) => {
        if (isNew(row)) {
          const found = inserts[row - loaded.length]?.values.find((v) => v.column === column);
          return found ? found.value : undefined;
        }
        const found = updates.get(keyOf(keyAt(row)))?.set.find((v) => v.column === column);
        return found ? found.value : raw;
      },
      rowState: (row) => (isNew(row) ? "new" : deletes.has(keyOf(keyAt(row))) ? "deleted" : undefined),
      isChanged: (row, column) => (isNew(row) ? !!inserts[row - loaded.length]?.values.some((v) => v.column === column) : !!updates.get(keyOf(keyAt(row)))?.set.some((v) => v.column === column)),
      commit: (row, column, text) => {
        if (isNew(row)) {
          setRowEdits((e) => editInsertCell(e, row - loaded.length, column, text));
          return;
        }
        const original = cellText(loaded[row][table.columns.findIndex((c) => c.name === column)] ?? null);
        setRowEdits((e) => editCell(e, keyAt(row), column, original, text));
      },
      selection: picked,
      onSelect: setPicked,
    };
  }, [canEditRows, rowEdits, loaded, inserts, keyAt, picked, table.columns]);

  // The system dialog asks about replacing a file, so a chosen path may be overwritten.
  const saveDdl = async () => {
    if (!ddl) return;
    try {
      const path = await save({ defaultPath: `${table.name}.sql`, filters: [{ name: "SQL", extensions: ["sql"] }] });
      if (path) await api.saveText(path, ddl, true);
    } catch (e) {
      setError(errorMessage(e));
    }
  };

  // The rows picked by their numbers, in order.
  const pickedRows = useMemo(() => {
    if (!picked) return [];
    const lo = Math.min(picked.from, picked.to);
    const hi = Math.max(picked.from, picked.to);
    return Array.from({ length: hi - lo + 1 }, (_, i) => lo + i);
  }, [picked]);

  const deleteRows = (confirmed = false) => {
    if (pickedRows.length === 0) return;
    const savedKeys = pickedRows.filter((r) => r < loaded.length).map((r) => keyAt(r));
    const newOrdinals = pickedRows.filter((r) => r >= loaded.length).map((r) => r - loaded.length);
    const marked = (k: Value[]) => rowEdits.some((e) => e.kind === "delete" && keyOf(e.key) === keyOf(k));
    // Picking only rows already marked takes the marks off; otherwise every saved row is marked.
    const unmark = savedKeys.length > 0 && savedKeys.every(marked);
    // Saved rows ask first (when the setting is on); the delete itself is only staged until Review.
    if (getSettings().confirmDelete && !confirmed && savedKeys.length > 0 && !unmark) {
      setConfirmingDelete(true);
      return;
    }
    setRowEdits((e) => {
      let next = setDeleted(e, savedKeys, !unmark);
      // Highest first, so removing one new row does not shift the numbering of the next.
      for (const n of [...newOrdinals].sort((x, y) => y - x)) next = removeInsert(next, n);
      return next;
    });
    setPicked(null);
  };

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
    // Counting every row is the slow part on a big table. Turning a page or changing the sort
    // reuses the count; Reload and every write change `reloads`, which counts again.
    const countKey = `${conn.id}|${schema}|${table.name}|${reloads}|${filter}`;
    const known = counted.current?.key === countKey ? counted.current.total : undefined;
    api
      .tablePage(conn.id, schema, table.name, sort, offset, PAGE_SIZE, known, filter)
      .then((p) => {
        if (!current) return;
        counted.current = { key: countKey, total: p.total };
        setPage(p);
        setError(null);
        setFilterError(null);
        // Rows can disappear between visits; land on the last page that exists. If the count was
        // reused it may be out of date, so count again instead.
        if (p.rows.length === 0 && p.total > 0 && pageIndex > 0) {
          if (known !== undefined) setReloads((n) => n + 1);
          else setPageIndex(Math.max(0, Math.ceil(p.total / PAGE_SIZE) - 1));
        }
      })
      // A mistake in the condition is shown beside it, and the rows already on screen stay.
      .catch((e) => current && (filter ? setFilterError(errorMessage(e)) : setError(errorMessage(e))))
      .finally(() => current && setLoading(false));
    return () => {
      current = false;
    };
  }, [conn.id, schema, table.name, sort, offset, reloads, pageIndex, view, filter]);

  const applyOrder = (text: string): boolean => {
    const r = parseOrderBy(text, table.columns.map((c) => c.name));
    if (!r.ok) {
      setOrderError(r.error);
      return false;
    }
    setOrderError(null);
    setPageIndex(0);
    setSort(r.sort);
    // Reading it back normalises the text (`name desc` becomes `name DESC`).
    setOrderDraft(formatOrderBy(r.sort));
    return true;
  };
  const run = () => {
    if (applyOrder(orderDraft)) applyFilter(filterDraft);
  };

  const applyFilter = (text: string) => {
    const f = text.trim();
    setFilterDraft(text);
    setPageIndex(0);
    setPicked(null);
    if (f === filter) setReloads((n) => n + 1);
    else setFilter(f);
  };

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
        {view === "data" && (
          <>
            <div className="toolbar-gap" />
            <button type="button" className="icon-btn bordered" aria-label="Add row" disabled={!canEditRows} title={whyNotEditable ?? "Add a row at the end of the grid"} onClick={() => setRowEdits((e) => addInsert(e))}>
              <Icon d={PATHS.plus} size={15} />
            </button>
            <button type="button" className="icon-btn bordered" aria-label="Delete row" disabled={!canEditRows || pickedRows.length === 0} title={whyNotEditable ?? (pickedRows.length === 0 ? "Select rows by their numbers first (drag down the numbers to pick several), then delete them" : `Delete ${pickedRows.length === 1 ? "the selected row" : `${pickedRows.length} selected rows`}`)} onClick={() => deleteRows()}>
              <Icon d={PATHS.trash} size={15} />
            </button>
            <button type="button" className="icon-btn bordered" aria-label="Undo all changes" disabled={rowEdits.length === 0} title={rowEdits.length === 0 ? "No changes to undo" : `Undo ${rowEdits.length} ${rowEdits.length === 1 ? "change" : "changes"}`} onClick={() => (setRowEdits([]), setPicked(null))}>
              <Icon d={PATHS.undo} size={15} />
            </button>
            <button type="button" className="icon-btn bordered apply-btn" aria-label={`Review and apply${rowEdits.length > 0 ? ` ${rowEdits.length} changes` : ""}`} disabled={rowEdits.length === 0} title={rowEdits.length === 0 ? (whyNotEditable ?? "Double-click a cell to edit it") : `Review and apply ${rowEdits.length} ${rowEdits.length === 1 ? "change" : "changes"}`} onClick={() => setDialog("review-rows")}>
              <Icon d={PATHS.check} size={15} width={2.4} />
              {rowEdits.length > 0 && <span className="apply-count">{rowEdits.length}</span>}
            </button>
          </>
        )}
        {view === "ddl" && (
          <>
            <div className="toolbar-gap" />
            <Button
              type="button"
              disabled={!ddl}
              onClick={async () => {
                if (ddl) flashCopy((await copyText(ddl)) ? "Copied" : "Copy failed");
              }}
            >
              {copied ?? "Copy"}
            </Button>
            <Button type="button" disabled={!ddl} onClick={() => void saveDdl()}>
              Save as .sql
            </Button>
            <Button type="button" className="primary-lite" disabled={!ddl} onClick={() => ddl && onOpenInEditor(ddl)}>
              Open in editor
            </Button>
          </>
        )}
        {view === "structure" && (
          <>
            <div className="toolbar-gap" />
            <Button type="button" disabled={!detail || detail.kind === "view"} title={detail?.kind === "view" ? "Views cannot be changed here" : undefined} onClick={() => setDialog("column")}>
              <Icon d={PATHS.plus} size={13} width={2.5} /> Add column
            </Button>
            <Button type="button" disabled={!detail || detail.kind === "view"} title={detail?.kind === "view" ? "Views cannot be changed here" : undefined} onClick={() => setDialog("index")}>
              Add index
            </Button>
            <Button type="button" className="primary-lite" disabled={pending.length === 0} title={pending.length === 0 ? "Add a column or an index first" : undefined} onClick={() => setDialog("review")}>
              Review &amp; apply{pending.length > 0 ? ` (${pending.length})` : ""}
            </Button>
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
        <div className="order-field where-field">
          <span className="kw">WHERE</span>
          <ConditionInput
            value={filterDraft}
            onChange={setFilterDraft}
            onSubmit={run}
            onEscape={() => applyFilter("")}
            columns={table.columns}
            label="Filter rows with a condition"
            placeholder="e.g. status = 'active' AND total > 100"
          />
        </div>
        <div className="order-field">
          <span className="kw">ORDER BY</span>
          <ConditionInput
            value={orderDraft}
            onChange={setOrderDraft}
            onSubmit={run}
            onEscape={() => (setOrderDraft(""), setSort(null), setPageIndex(0))}
            columns={table.columns}
            words={["ASC", "DESC"]}
            label="Order by"
            placeholder="Type a column, or click a column header"
          />
        </div>
        <Button type="button" disabled={filterDraft.trim() === filter && !filterError && orderDraft === formatOrderBy(sort)} onClick={run}>
          Run
        </Button>
        <Button type="button" disabled={filterDraft === "" && filter === ""} onClick={() => applyFilter("")}>
          Clear
        </Button>
        {filter && !filterError && <span className="dim filter-note">{fmt(total)} {total === 1 ? "row matches" : "rows match"}</span>}
        {(orderError ?? filterError) && <span className="filter-error" role="alert">{orderError ?? filterError}</span>}
      </div>

      {error ? (
        <div className="grid-message error" role="alert">
          <strong>Could not load {table.name}</strong>
          <span>{error}</span>
          <Button type="button" onClick={() => setReloads((n) => n + 1)}>
            Try again
          </Button>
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
              rows={gridRows}
              offset={offset}
              edit={gridEdit}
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
      {confirmingDelete && (
        <ConfirmDialog
          title={pickedRows.length === 1 ? "Delete this row?" : `Delete ${pickedRows.length} rows?`}
          message={`${pickedRows.length === 1 ? "The row is" : "The rows are"} marked for deletion. Nothing is removed from the database until you review and apply the changes.`}
          confirmLabel="Mark for deletion"
          onCancel={() => setConfirmingDelete(false)}
          onConfirm={() => {
            setConfirmingDelete(false);
            deleteRows(true);
          }}
        />
      )}
      {dialog === "review" && (
        <ReviewChangesDialog
          conn={conn}
          subject={conn.config.driver === "sqlite" ? table.name : `${schema}.${table.name}`}
          changes={pending}
          source={schemaSource}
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
      {dialog === "review-rows" && (
        <ReviewChangesDialog
          conn={conn}
          subject={conn.config.driver === "sqlite" ? table.name : `${schema}.${table.name}`}
          changes={rowEdits}
          source={rowSource}
          onBack={() => setDialog(null)}
          onApplied={(applied) => {
            setRowEdits((e) => e.filter((x) => !applied.includes(x)));
            setPicked(null);
            setReloads((n) => n + 1);
            if (applied.length === rowEdits.length) setDialog(null);
          }}
        />
      )}
    </div>
  );
}
