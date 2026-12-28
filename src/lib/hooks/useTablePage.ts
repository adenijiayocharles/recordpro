import { useCallback, useEffect, useRef, useState } from "react";
import { api, errorMessage, type Page, type Sort, type TableInfo } from "@/lib/api";
import { formatOrderBy, parseOrderBy } from "@/lib/db/orderBy";
import type { Conn, TableViewMode } from "@/lib/types";

export const PAGE_SIZE = 500;
/** Milliseconds. */
const SLOW_AFTER = 500;

interface Args {
  conn: Conn;
  schema: string;
  table: TableInfo;
  /** Rows are only fetched while the Data view is showing. */
  view: TableViewMode;
  /** Bumped by the parent (after an import) to fetch again. */
  externalReload: number;
  /** A new filter took effect, so anything chosen in the old rows no longer applies. */
  onFilterApplied: () => void;
}

/**
 * One table's page of rows and everything that decides which: sort, page number, the WHERE and
 * ORDER BY boxes, and the row count (counted once, then reused while paging and sorting).
 */
export function useTablePage({ conn, schema, table, view, externalReload, onFilterApplied }: Args) {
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
  const counted = useRef<{ key: string; total: number } | null>(null);
  // The load that is running, so that it can be stopped.
  const running = useRef<string | null>(null);
  // Set once a load has taken long enough to be worth offering Stop.
  const [slow, setSlow] = useState(false);
  useEffect(() => {
    if (!loading) {
      setSlow(false);
      return;
    }
    const timer = setTimeout(() => setSlow(true), SLOW_AFTER);
    return () => clearTimeout(timer);
  }, [loading]);

  const offset = pageIndex * PAGE_SIZE;

  useEffect(() => {
    if (externalReload > 0) setReloads((n) => n + 1);
  }, [externalReload]);

  useEffect(() => {
    if (view !== "data") return;
    let current = true;
    setLoading(true);
    // Counting every row is the slow part on a big table. Turning a page or changing the sort
    // reuses the count; Reload and every write change `reloads`, which counts again.
    const countKey = `${conn.id}|${schema}|${table.name}|${reloads}|${filter}`;
    const known = counted.current?.key === countKey ? counted.current.total : undefined;
    const job = crypto.randomUUID();
    running.current = job;
    api
      .tablePage(conn.id, schema, table.name, sort, offset, PAGE_SIZE, known, filter, job)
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
      .finally(() => {
        if (running.current === job) running.current = null;
        if (current) setLoading(false);
      });
    return () => {
      current = false;
      // A page nobody is waiting for any more is not left running.
      if (running.current === job) {
        running.current = null;
        api.cancelPage(job).catch(() => {});
      }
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
    onFilterApplied();
    if (f === filter) setReloads((n) => n + 1);
    else setFilter(f);
  };

  const total = page?.total ?? 0;
  const shown = page?.rows.length ?? 0;
  const from = shown === 0 ? 0 : offset + 1;
  const to = offset + shown;
  const lastPage = Math.max(0, Math.ceil(total / PAGE_SIZE) - 1);

  // Click cycles a column: ascending, then descending, then back to table order.
  const cycleSort = useCallback((column: string) => {
    setPageIndex(0);
    setSort((s) => {
      if (!s || s.column !== column) return { column, dir: "asc" };
      return s.dir === "asc" ? { column, dir: "desc" } : null;
    });
  }, []);

  return {
    sort,
    setSort,
    pageIndex,
    setPageIndex,
    page,
    error,
    setError,
    loading,
    filter,
    filterDraft,
    setFilterDraft,
    filterError,
    orderDraft,
    setOrderDraft,
    orderError,
    applyFilter,
    applyOrder,
    run,
    cycleSort,
    reloads,
    reload: () => setReloads((n) => n + 1),
    slow: slow && loading,
    stop: () => {
      if (running.current) api.cancelPage(running.current).catch((e) => setError(`Could not stop it: ${errorMessage(e)}`));
    },
    offset,
    total,
    shown,
    from,
    to,
    lastPage,
  };
}
