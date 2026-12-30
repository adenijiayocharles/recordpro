import { useCallback, useEffect, useRef, useState } from "react";
import { api, errorMessage, type Page, type Sort, type TableInfo } from "@/lib/api";
import { formatOrderBy, parseOrderBy } from "@/lib/db/orderBy";
import type { Conn, TableViewMode } from "@/lib/types";

export const PAGE_SIZE = 500;
/** Milliseconds. */
const SLOW_AFTER = 500;
/** Sent as the count the caller already has, so a page never waits for one to be made. */
const NOT_COUNTING = 0;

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
  // Counting every row is the slow part on a big table, so it is asked for apart from the rows.
  // It is made once, then kept while paging and sorting; Reload and every write count again.
  const [counted, setCounted] = useState<{ key: string; total: number | null } | null>(null);
  const countKey = `${conn.id}|${schema}|${table.name}|${reloads}|${filter}`;
  const countedKey = useRef<string | null>(null);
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
    if (view !== "data" || countedKey.current === countKey) return;
    let current = true;
    const job = crypto.randomUUID();
    let finished = false;
    api
      .tableCount(conn.id, schema, table.name, filter, job)
      .then((total) => {
        if (!current) return;
        countedKey.current = countKey;
        setCounted({ key: countKey, total });
      })
      // The rows are still worth showing; the total is just left out. A bad filter is reported by the page.
      .catch(() => current && setCounted({ key: countKey, total: null }))
      .finally(() => (finished = true));
    return () => {
      current = false;
      if (!finished) api.cancelPage(job).catch(() => {});
    };
  }, [conn.id, schema, table.name, filter, view, countKey]);

  useEffect(() => {
    if (view !== "data") return;
    let current = true;
    setLoading(true);
    const job = crypto.randomUUID();
    running.current = job;
    api
      .tablePage(conn.id, schema, table.name, sort, offset, PAGE_SIZE, NOT_COUNTING, filter, job)
      .then((p) => {
        if (!current) return;
        setPage(p);
        setError(null);
        setFilterError(null);
        // Rows can disappear between visits; count afresh and land on the last page there is.
        if (p.rows.length === 0 && pageIndex > 0) {
          const countJob = crypto.randomUUID();
          api
            .tableCount(conn.id, schema, table.name, filter, countJob)
            .then((total) => {
              if (!current) return;
              countedKey.current = countKey;
              setCounted({ key: countKey, total });
              setPageIndex(Math.max(0, Math.ceil(total / PAGE_SIZE) - 1));
            })
            .catch((e) => current && setError(errorMessage(e)));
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
  }, [conn.id, schema, table.name, sort, offset, reloads, pageIndex, view, filter, countKey]);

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

  /** Null until the count arrives, and for good if it fails. */
  const total = counted?.key === countKey ? counted.total : null;
  const shown = page?.rows.length ?? 0;
  const from = shown === 0 ? 0 : offset + 1;
  const to = offset + shown;
  // Until the count is in, a full page is taken to have another after it.
  const lastPage = total === null ? pageIndex + (shown === PAGE_SIZE ? 1 : 0) : Math.max(0, Math.ceil(total / PAGE_SIZE) - 1);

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
    counting: counted?.key !== countKey,
    shown,
    from,
    to,
    lastPage,
  };
}
