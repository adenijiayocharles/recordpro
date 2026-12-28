import { fromText } from "@/lib/grid/binary";
import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import { formatCount } from "@/lib/grid/format";
import { DataGrid, type GridEdit } from "@/components/table/DataGrid";
import { Icon, PATHS } from "@/components/common/Icon";
import { api, errorMessage, type Cell, type ColumnInfo, type Change, type ForeignKey, type RowEdit, type TableInfo, type Value } from "@/lib/api";
import { addInsert, addInsertValues, cellText, editCell, editInsertCell, insertsOf, keyOf, removeInsert, setDeleted, summarizeEdit } from "@/lib/db/edits";
import { badge as changeBadge, columnsAfter, summarize as summarizeChange } from "@/lib/db/changes";
import { describeColumn } from "@/lib/grid/columnKind";
import { DdlView } from "@/components/table/DdlView";
import { StructureView } from "@/components/table/StructureView";
import { AddColumnDialog } from "@/components/dialogs/AddColumnDialog";
import { AddIndexDialog } from "@/components/dialogs/AddIndexDialog";
import { ReviewChangesDialog, type ReviewSource } from "@/components/dialogs/ReviewChangesDialog";
import { ColumnEditDialog } from "@/components/dialogs/ColumnEditDialog";
import type { RowAction } from "@/components/table/StructureView";
import { save } from "@tauri-apps/plugin-dialog";
import type { ColumnRequest, Conn, Status, TableViewMode } from "@/lib/types";
import { Button } from "@/components/common/ui";
import { DataFilterBar } from "@/components/table/DataFilterBar";
import { formatOrderBy } from "@/lib/db/orderBy";
import { ConfirmDialog } from "@/components/dialogs/ConfirmDialog";
import { getSettings } from "@/lib/app/settings";
import { joinFilter } from "@/lib/db/quickFilter";
import { referenceFilter, referencingRows } from "@/lib/db/followRef";
import { qualifiedName } from "@/lib/db/sql";
import { copyText } from "@/lib/app/clipboard";
import { useFlash } from "@/lib/hooks/useFlash";
import { useTablePage } from "@/lib/hooks/useTablePage";
import { useLoad } from "@/lib/hooks/useLoad";

export { PAGE_SIZE } from "@/lib/hooks/useTablePage";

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
  /** Open a table's data with a WHERE condition: how a foreign key leads to the row it points at. */
  onOpenReference: (schema: string, table: string, filter: string) => void;
  /** A condition another screen asks for (a followed foreign key); applied each time `seq` changes. */
  openFilter?: { text: string; seq: number };
  /** A column action picked in the Explorer; `onColumnRequestDone` once it has been carried out. */
  columnRequest?: ColumnRequest;
  onColumnRequestDone?: () => void;
  /** Told whether this tab holds edits or structure changes that have not been applied. */
  onUnsaved?: (dirty: boolean) => void;
}

export function TableView({ conn, schema, table, active, onStatus, view, onView, onOpenInEditor, onSchemaChanged, externalReload, onOpenReference, openFilter, columnRequest, onColumnRequestDone, onUnsaved }: Props) {
  const [picked, setPicked] = useState<{ from: number; to: number } | null>(null);
  const {
    sort, setSort, pageIndex, setPageIndex, page, error, loading, filter, filterDraft, setFilterDraft, filterError, slow, stop,
    orderDraft, setOrderDraft, orderError, applyFilter, run, cycleSort, reloads, reload, offset, total, counting, shown, from, to, lastPage,
  } = useTablePage({ conn, schema, table, view, externalReload, onFilterApplied: () => setPicked(null) });
  const [selected, setSelected] = useState<ColumnInfo | null>(null);
  // A followed foreign key asks this table to show one row: apply its condition once per request.
  const askedSeq = useRef(0);
  useEffect(() => {
    if (!openFilter || openFilter.seq === askedSeq.current) return;
    askedSeq.current = openFilter.seq;
    applyFilter(openFilter.text);
    // applyFilter changes every render; the request is what matters.
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [openFilter?.seq]);
  const [ddl, setDdl] = useState<string | null>(null);
  const [copied, flashCopy] = useFlash<"Copied" | "Copy failed">();
  const [saveError, setSaveError] = useState<string | null>(null);
  // Why the keys could not be read, shown instead of a loading message that would never end.
  const [pending, setPending] = useState<Change[]>([]);
  const [discarding, setDiscarding] = useState<"rows" | "structure" | null>(null);
  const [dialog, setDialog] = useState<"column" | "index" | "review" | "review-rows" | null>(null);
  // Pending row edits, from the data grid.
  const [rowEdits, setRowEdits] = useState<RowEdit[]>([]);
  const [confirmingDelete, setConfirmingDelete] = useState(false);
  // Rows waiting for the answer to "Delete this row?", when they came from the right-click menu.
  const [toDelete, setToDelete] = useState<number[] | null>(null);
  const [edit, setEdit] = useState<{ mode: "rename" | "type"; column: string } | null>(null);
  const dirty = rowEdits.length > 0 || pending.length > 0;
  const unsavedRef = useRef(onUnsaved);
  useEffect(() => {
    unsavedRef.current = onUnsaved;
  });
  useEffect(() => {
    unsavedRef.current?.(dirty);
  }, [dirty]);
  useEffect(() => () => unsavedRef.current?.(false), []);
  const queue = (c: Change) => setPending((p) => [...p, c]);
  const onRowAction = (a: RowAction) => {
    if (a.kind === "rename" || a.kind === "type") setEdit({ mode: a.kind, column: a.column });
    else if (a.kind === "drop_column") queue({ kind: "drop_column", name: a.column });
    else if (a.kind === "drop_index") queue({ kind: "drop_index", name: a.name });
  };
  /** The column ticked when Add index is opened from a column. */
  const [indexColumns, setIndexColumns] = useState<string[]>([]);
  const [pendingSql, setPendingSql] = useState<string[]>([]);
  const [pendingProblem, setPendingProblem] = useState<string | null>(null);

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
  // Why they could not be read is shown instead of a loading message that would never end.
  const { data: detail, error: detailError } = useLoad(
    () => (view === "ddl" ? Promise.resolve(null) : api.tableDetail(conn.id, schema, table.name)),
    `${conn.id}|${schema}|${table.name}|${view === "ddl"}|${reloads}`,
  );

  const pkColumns = useMemo(() => detail?.columns.filter((c) => c.keys.includes("PK")).map((c) => c.name) ?? [], [detail]);
  const readOnly = conn.config.advanced.read_only;

  // Carry out a column action from the Explorer once the table's columns are known.
  const doneRequest = useRef(0);
  useEffect(() => {
    if (!columnRequest || columnRequest.seq === doneRequest.current || (!detail && !detailError)) return;
    doneRequest.current = columnRequest.seq;
    onColumnRequestDone?.();
    const { action, column } = columnRequest;
    if (!detail || detail.kind === "view" || readOnly || !detail.columns.some((c) => c.name === column)) return;
    const dropped = pending.some((p) => p.kind === "drop_column" && p.name === column);
    if (action === "index") {
      const renamed = pending.find((p) => p.kind === "rename_column" && p.from === column);
      const name = renamed?.kind === "rename_column" ? renamed.to : column;
      setIndexColumns(columnsAfter(detail.columns.map((c) => c.name), pending).includes(name) ? [name] : []);
      setDialog("index");
    } else if (!dropped) {
      onRowAction({ kind: action === "drop" ? "drop_column" : "rename", column });
    }
    // Only a new request, or the columns arriving, should run this.
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [columnRequest?.seq, detail, detailError]);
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
    const valueAt = (row: number, column: string, raw: Cell): Cell | undefined => {
      if (isNew(row)) {
        const found = inserts[row - loaded.length]?.values.find((v) => v.column === column);
        return found ? found.value : undefined;
      }
      const found = updates.get(keyOf(keyAt(row)))?.set.find((v) => v.column === column);
      return found ? found.value : raw;
    };
    return {
      loadedCount: loaded.length,
      valueAt,
      rowState: (row) => (isNew(row) ? "new" : deletes.has(keyOf(keyAt(row))) ? "deleted" : undefined),
      isChanged: (row, column) => (isNew(row) ? !!inserts[row - loaded.length]?.values.some((v) => v.column === column) : !!updates.get(keyOf(keyAt(row)))?.set.some((v) => v.column === column)),
      commit: (row, column, typed) => {
        const at = table.columns.findIndex((c) => c.name === column);
        const text = typed === null ? null : fromText(typed, table.columns[at]?.data_type ?? "", loaded[row]?.[at] ?? null);
        if (isNew(row)) {
          setRowEdits((e) => editInsertCell(e, row - loaded.length, column, text));
          return;
        }
        setRowEdits((e) => editCell(e, keyAt(row), column, loaded[row][at] ?? null, text));
      },
      selection: picked,
      onSelect: setPicked,
      addRow: () => setRowEdits((e) => addInsert(e)),
      cloneRows: (rows) =>
        setRowEdits((e) =>
          rows.reduce((acc, row) => {
            // The key and generated columns are left out, so the copy gets its own.
            const values: Value[] = [];
            table.columns.forEach((c, i) => {
              if (pkColumns.includes(c.name) || detail?.columns.find((d) => d.name === c.name)?.generated) return;
              const v = valueAt(row, c.name, loaded[row]?.[i] ?? null);
              if (v !== undefined) values.push({ column: c.name, value: cellText(v) });
            });
            return addInsertValues(acc, values);
          }, e),
        ),
      deleteRows: (rows) => deleteRows(false, rows),
      addRows: (made) =>
        setRowEdits((e) =>
          made.reduce(
            (acc, cells) => addInsertValues(acc, cells.flatMap((v, i) => (v === undefined || !table.columns[i] ? [] : [{ column: table.columns[i].name, value: v === null ? null : fromText(v, table.columns[i].data_type, null) }]))),
            e,
          ),
        ),
    };
    // deleteRows is defined below and only reads state through its own closure.
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [canEditRows, rowEdits, loaded, inserts, keyAt, picked, table.columns, pkColumns, detail]);

  // What the database holds is what other rows point at, so pending edits are ignored here.
  const referencing = useMemo(() => {
    const keys = detail?.referenced_by ?? [];
    if (keys.length === 0) return undefined;
    return (row: number) => {
      const saved = loaded[row];
      if (!saved) return [];
      const valueOf = (column: string) => saved[table.columns.findIndex((c) => c.name === column)];
      return referencingRows(conn.config.driver, keys, conn.schema.schemas, schema, valueOf).map((r) => ({ label: r.label, run: () => onOpenReference(r.schema, r.table, r.filter) }));
    };
  }, [detail, loaded, table.columns, conn.schema, conn.config.driver, schema, onOpenReference]);

  // Foreign keys of this table whose target is in the explorer, by the columns they start from.
  const follow = useMemo(() => {
    const byColumn = new Map<string, ForeignKey>();
    for (const fk of detail?.foreign_keys ?? []) {
      const target = conn.schema.schemas.find((s) => s.name === fk.to_schema)?.tables.find((t) => t.name === fk.to_table);
      if (target) for (const c of fk.from_columns) byColumn.set(c, fk);
    }
    if (byColumn.size === 0) return undefined;
    return {
      has: (column: string) => byColumn.has(column),
      label: (column: string) => `Go to ${byColumn.get(column)?.to_table ?? "referenced row"}`,
      go: (row: number, column: string) => {
        const fk = byColumn.get(column);
        if (!fk) return;
        const target = conn.schema.schemas.find((s) => s.name === fk.to_schema)?.tables.find((t) => t.name === fk.to_table);
        const values = fk.from_columns.map((c) => {
          const i = table.columns.findIndex((x) => x.name === c);
          const raw = gridRows[row]?.[i] ?? null;
          return gridEdit ? gridEdit.valueAt(row, c, raw) : raw;
        });
        const where = target && referenceFilter(conn.config.driver, fk, target.columns, values);
        if (where) onOpenReference(fk.to_schema, fk.to_table, where);
      },
    };
  }, [detail, conn.schema, conn.config, table.columns, gridRows, gridEdit, onOpenReference]);

  // The system dialog asks about replacing a file, so a chosen path may be overwritten.
  const saveDdl = async () => {
    if (!ddl) return;
    setSaveError(null);
    try {
      const path = await save({ defaultPath: `${table.name}.sql`, filters: [{ name: "SQL", extensions: ["sql"] }] });
      if (path) await api.saveText(path, ddl, true);
    } catch (e) {
      setSaveError(errorMessage(e));
    }
  };

  // The rows picked by their numbers, in order.
  const pickedRows = useMemo(() => {
    if (!picked) return [];
    const lo = Math.min(picked.from, picked.to);
    const hi = Math.max(picked.from, picked.to);
    return Array.from({ length: hi - lo + 1 }, (_, i) => lo + i);
  }, [picked]);

  const deleteRows = (confirmed = false, target: number[] = pickedRows) => {
    if (target.length === 0) return;
    const savedKeys = target.filter((r) => r < loaded.length).map((r) => keyAt(r));
    const newOrdinals = target.filter((r) => r >= loaded.length).map((r) => r - loaded.length);
    const marked = (k: Value[]) => rowEdits.some((e) => e.kind === "delete" && keyOf(e.key) === keyOf(k));
    // Picking only rows already marked takes the marks off; otherwise every saved row is marked.
    const unmark = savedKeys.length > 0 && savedKeys.every(marked);
    // Saved rows ask first (when the setting is on); the delete itself is only staged until Review.
    if (getSettings().confirmDelete && !confirmed && savedKeys.length > 0 && !unmark) {
      setToDelete(target);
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
        rows: page ? `${formatCount(shown)}${total === null ? "" : ` of ${formatCount(total)}`} rows loaded` : undefined,
        column: selected ? describeColumn(selected) : undefined,
      });
    }
  }, [active, onStatus, page, shown, total, selected, view, detail, ddl]);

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
              {page ? (total === 0 ? "0 rows" : `${formatCount(from)}–${formatCount(to)}${total !== null ? ` of ${formatCount(total)}` : counting ? " of …" : ""}`) : "…"}
            </span>
            <button type="button" aria-label="Next page" disabled={pageIndex >= lastPage} onClick={() => setPageIndex((i) => i + 1)}>
              <Icon d={PATHS.next} size={14} />
            </button>
          </div>
        )}
        <button type="button" className="icon-btn bordered" aria-label="Reload" onClick={() => reload()}>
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
            <button type="button" className="icon-btn bordered" aria-label="Undo all changes" disabled={rowEdits.length === 0} title={rowEdits.length === 0 ? "No changes to undo" : `Undo ${rowEdits.length} ${rowEdits.length === 1 ? "change" : "changes"}`} onClick={() => setDiscarding("rows")}>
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
            <Button type="button" disabled={!detail || detail.kind === "view"} title={detail?.kind === "view" ? "Views cannot be changed here" : undefined} onClick={() => (setIndexColumns([]), setDialog("index"))}>
              Add index
            </Button>
            <Button type="button" className="primary-lite" disabled={pending.length === 0} title={pending.length === 0 ? "Add a column or an index first" : undefined} onClick={() => setDialog("review")}>
              Review &amp; apply{pending.length > 0 ? ` (${pending.length})` : ""}
            </Button>
          </>
        )}
      </div>

      {view === "structure" ? (
        <StructureView table={table.name} detail={detail} error={detailError} pending={pending} pendingSql={pendingSql} pendingProblem={pendingProblem} onDiscard={() => setDiscarding("structure")} onAction={detail && detail.kind !== "view" && !conn.config.advanced.read_only ? onRowAction : null} canChangeType={conn.config.driver === "postgres"} />
      ) : view === "ddl" ? (
        <>
          {saveError && (
            <div className="banner error" role="alert">
              Could not save the DDL: {saveError}
            </div>
          )}
          <DdlView conn={conn} schema={schema} table={table.name} reloads={reloads} onLoaded={setDdl} />
        </>
      ) : (
        <>
      <DataFilterBar
        columns={table.columns}
        filter={filter}
        filterDraft={filterDraft}
        onFilterDraft={setFilterDraft}
        filterError={filterError}
        onStop={slow ? stop : undefined}
        orderDraft={orderDraft}
        onOrderDraft={setOrderDraft}
        orderError={orderError}
        orderApplied={orderDraft === formatOrderBy(sort)}
        total={total}
        counting={counting}
        onRun={run}
        onClearFilter={() => applyFilter("")}
        onClearOrder={() => (setOrderDraft(""), setSort(null), setPageIndex(0))}
      />

      {error ? (
        <div className="grid-message error" role="alert">
          <strong>Could not load {table.name}</strong>
          <span>{error}</span>
          <Button type="button" onClick={() => reload()}>
            Try again
          </Button>
        </div>
      ) : (
        <div className={"grid-wrap" + (loading ? " loading" : "")} aria-busy={loading} style={{ position: "relative" }}>
          {page && total === 0 && (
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
              driver={conn.config.driver}
              sqlTable={qualifiedName(conn.config.driver, schema, table.name)}
              filled={detail?.columns}
              onQuickFilter={(_, condition) => applyFilter(joinFilter(filter, condition))}
              follow={follow}
              referencing={referencing}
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
          initialColumns={indexColumns}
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
      {discarding && (
        <ConfirmDialog
          title="Discard pending changes?"
          message={discarding === "rows" ? "Every row change not yet applied will be lost." : "Every structure change not yet applied will be lost."}
          confirmLabel="Discard changes"
          onCancel={() => setDiscarding(null)}
          onConfirm={() => {
            if (discarding === "rows") {
              setRowEdits([]);
              setPicked(null);
            } else setPending([]);
            setDiscarding(null);
          }}
        />
      )}
      {confirmingDelete && (
        <ConfirmDialog
          title={(toDelete ?? pickedRows).length === 1 ? "Delete this row?" : `Delete ${(toDelete ?? pickedRows).length} rows?`}
          message={`${(toDelete ?? pickedRows).length === 1 ? "The row is" : "The rows are"} marked for deletion. Nothing is removed from the database until you review and apply the changes.`}
          confirmLabel="Mark for deletion"
          onCancel={() => (setConfirmingDelete(false), setToDelete(null))}
          onConfirm={() => {
            setConfirmingDelete(false);
            deleteRows(true, toDelete ?? pickedRows);
            setToDelete(null);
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
            reload();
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
            reload();
            if (applied.length === rowEdits.length) setDialog(null);
          }}
        />
      )}
    </div>
  );
}
