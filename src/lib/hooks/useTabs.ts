import { useCallback, useLayoutEffect, useRef, useState } from "react";
import { api, type TableAction } from "@/lib/api";
import { routineKey } from "@/lib/db/routines";
import { afterClose, afterDrop, afterSchemaDrop, afterTableAction, tabConnId } from "@/lib/app/tabs";
import type { ColumnActionName, Conn, Tab, TableViewMode } from "@/lib/types";
import type { RoutineKind } from "@/lib/api";

/** A question that has to be answered before work is thrown away. */
export interface PendingClose {
  txn: boolean;
  edits: boolean;
  /** A routine is running, and closing stops it. */
  running: boolean;
  run: () => void;
  cancel?: () => void;
}

const HISTORY_TAB: Tab = { key: "history", kind: "history", title: "History" };

/**
 * The open tabs, which one is showing, how each kind opens, and how they close. Consoles with an
 * open transaction ask before closing. `onActiveChanged` runs when the showing tab changes because
 * of a close, so the caller can clear what it showed for the old one (the status bar).
 */
export function useTabs(onActiveChanged: () => void) {
  const [tabs, setTabs] = useState<Tab[]>([]);
  const [activeKey, setActiveKey] = useState<string | null>(null);
  /** Consoles with a manual transaction open, and a close waiting for a yes. */
  const openTxns = useRef(new Set<string>());
  /** Table tabs with edits or structure changes that have not been applied. */
  const unsaved = useRef(new Set<string>());
  /** Routine tabs with a run that has not ended, and how to stop it. */
  const running = useRef(new Map<string, () => Promise<unknown>>());
  const [pendingClose, setPendingClose] = useState<PendingClose | null>(null);
  const consoles = useRef(0);
  const compares = useRef(0);
  const filters = useRef(0);
  const columnAsks = useRef(0);
  const routines = useRef(0);
  const runAsks = useRef(0);

  const activeTab = tabs.find((t) => t.key === activeKey) ?? null;
  /** For work that finishes later and must see the tabs as they are by then. */
  const latest = useRef({ tabs, activeKey });
  useLayoutEffect(() => {
    latest.current = { tabs, activeKey };
  }, [tabs, activeKey]);

  const openTab = useCallback((tab: Tab) => {
    setTabs((ts) => (ts.some((t) => t.key === tab.key) ? ts : [...ts, tab]));
    setActiveKey(tab.key);
  }, []);

  const setTableView = (key: string, view: TableViewMode) => setTabs((ts) => ts.map((t) => (t.kind === "table" && t.key === key ? { ...t, view } : t)));

  /** `filter` is a WHERE condition to show only some rows, as when a foreign key is followed. */
  const openTable = (conn: Conn, schema: string, table: string, view: TableViewMode = "data", filter?: string) => {
    const key = `${conn.id}/${schema}/${table}`;
    const asked = filter === undefined ? undefined : { text: filter, seq: ++filters.current };
    // An open tab switches to the view asked for rather than opening a second one.
    setTabs((ts) => ts.map((t) => (t.kind === "table" && t.key === key ? { ...t, view, ...(asked ? { filter: asked } : {}) } : t)));
    openTab({ key, kind: "table", connId: conn.id, schema, table, title: table, view, filter: asked });
  };

  /** The Structure view carries the action out, then calls `clearColumnRequest` so it cannot replay. */
  const openColumnAction = (conn: Conn, schema: string, table: string, column: string, action: ColumnActionName) => {
    const key = `${conn.id}/${schema}/${table}`;
    const columnRequest = { action, column, seq: ++columnAsks.current };
    openTable(conn, schema, table, "structure");
    setTabs((ts) => ts.map((t) => (t.kind === "table" && t.key === key ? { ...t, columnRequest } : t)));
  };

  const clearColumnRequest = (key: string) => setTabs((ts) => ts.map((t) => (t.kind === "table" && t.key === key ? { ...t, columnRequest: undefined } : t)));

  /** `name` is null for a new one. `run` opens the run form, and again if the tab is already open. */
  const openRoutine = (conn: Conn, schema: string, routineKind: RoutineKind, name: string | null, run?: boolean) => {
    const key = name === null ? `routine:new:${++routines.current}` : routineKey(conn.id, schema, routineKind, name);
    const asked = run ? ++runAsks.current : undefined;
    setTabs((ts) => ts.map((t) => (t.kind === "routine" && t.key === key && asked ? { ...t, run: asked } : t)));
    openTab({ key, kind: "routine", connId: conn.id, schema, routineKind, name, title: name ?? `new ${routineKind}`, run: asked });
  };

  /** A new routine's tab becomes the tab of what was saved. */
  const routineSaved = (oldKey: string, routineKind: RoutineKind, name: string) => {
    const old = latest.current.tabs.find((t) => t.key === oldKey);
    if (!old || old.kind !== "routine" || old.name !== null) return;
    const key = routineKey(old.connId, old.schema, routineKind, name);
    unsaved.current.delete(oldKey);
    setTabs((ts) => ts.filter((t) => t.key !== key).map((t) => (t.key === oldKey ? { ...old, key, routineKind, name, title: name } : t)));
    setActiveKey((active) => (active === oldKey ? key : active));
  };

  const openDiagram = (conn: Conn, schema: string, focus?: string) => {
    const key = `diagram:${conn.id}/${schema}`;
    setTabs((ts) => ts.map((t) => (t.kind === "diagram" && t.key === key ? { ...t, focus } : t)));
    openTab({ key, kind: "diagram", connId: conn.id, schema, focus, title: `${schema} diagram` });
  };

  const openCollection = (conn: Conn, database: string, collection: string) =>
    openTab({ key: `${conn.id}/${database}/${collection}`, kind: "collection", connId: conn.id, database, collection, title: collection });

  /** `group` is a key group from the explorer (`session:*`), or `(no prefix)`. */
  const openRedis = (conn: Conn, database: string, group: string) => {
    const db = Number(database.replace(/^db/, "")) || 0;
    const pattern = group.endsWith(":*") ? group : "*";
    openTab({ key: `redis:${conn.id}/${db}/${pattern}`, kind: "redis", connId: conn.id, db, pattern, title: `db${db} ${pattern}` });
  };

  const openCompare = (conn: Conn, schema?: string, table?: string) => {
    compares.current += 1;
    openTab({
      key: `compare:${compares.current}`,
      kind: "compare",
      title: table ? `Compare ${table}` : "Data compare",
      left: schema && table ? { connId: conn.id, schema, table } : undefined,
    });
  };

  const openConsole = (conn: Conn, sql: string, run: boolean) => {
    consoles.current += 1;
    openTab({
      key: `console:${consoles.current}`,
      kind: "console",
      connId: conn.id,
      title: consoles.current === 1 ? "console" : `console ${consoles.current}`,
      initialSql: sql,
      autoRun: run,
    });
  };

  const openHistory = () => openTab(HISTORY_TAB);

  const stopRuns = (keys: Iterable<string>) => {
    const stops = [...keys].flatMap((k) => {
      const stop = running.current.get(k);
      running.current.delete(k);
      return stop ? [stop().catch(() => undefined)] : [];
    });
    return Promise.all(stops);
  };

  const closeNow = (keys: string[], keep?: string) => {
    const gone = new Set(keys);
    if (gone.size === 0) return;
    const { tabs, activeKey } = latest.current;
    void stopRuns(gone);
    gone.forEach((k) => (openTxns.current.delete(k), unsaved.current.delete(k)));
    for (const t of tabs) {
      // Closing a console closes its pinned connection, rolling back anything left open.
      if (gone.has(t.key) && t.kind === "console") void api.endSession(t.connId, t.key).catch(() => undefined);
    }
    const next = afterClose(tabs, activeKey, gone, keep);
    setTabs(next.rest);
    if (next.activeChanged) {
      setActiveKey(next.activeKey);
      onActiveChanged();
    }
  };

  /** Run `run` now if the tabs in `keys` hold nothing that would be lost, else once the person says so. */
  const guard = (keys: string[], run: () => void, cancel?: () => void) => {
    const txn = keys.some((k) => openTxns.current.has(k));
    const edits = keys.some((k) => unsaved.current.has(k));
    const busy = keys.filter((k) => running.current.has(k));
    // Stopped before anything else, while the connection is still there to do it.
    const go = busy.length ? () => void stopRuns(busy).then(run) : run;
    if (txn || edits || busy.length) setPendingClose({ txn, edits, running: busy.length > 0, run: go, cancel });
    else run();
  };

  /** Close several tabs at once. If the open tab goes, `keep` (or the nearest one left) takes its place. */
  const closeTabs = (keys: string[], keep?: string) => guard(keys, () => closeNow(keys, keep));

  /** Ask before a data source's tabs go. Resolves false if the answer is no. */
  const confirmLosing = (connId: string) =>
    new Promise<boolean>((resolve) => {
      const keys = latest.current.tabs.filter((t) => tabConnId(t) === connId).map((t) => t.key);
      guard(keys, () => resolve(true), () => resolve(false));
    });

  /** Whether closing everything would lose something. */
  const hasUnsaved = () => openTxns.current.size > 0 || unsaved.current.size > 0 || running.current.size > 0;
  const guardAll = (run: () => void, cancel?: () => void) => guard(latest.current.tabs.map((t) => t.key), run, cancel);

  const confirmClose = () => {
    if (!pendingClose) return;
    setPendingClose(null);
    pendingClose.run();
  };

  const cancelClose = () => {
    setPendingClose(null);
    pendingClose?.cancel?.();
  };

  /** A console reports whether it has a transaction open. */
  const setTxn = (key: string, open: boolean) => {
    if (open) openTxns.current.add(key);
    else openTxns.current.delete(key);
  };

  const setUnsaved = (key: string, dirty: boolean) => {
    if (dirty) unsaved.current.add(key);
    else unsaved.current.delete(key);
  };

  /** A routine tab reports how to stop its run, and null once it has ended. */
  const setRunning = (key: string, stop: (() => Promise<unknown>) | null) => {
    if (stop) running.current.set(key, stop);
    else running.current.delete(key);
  };

  /** A data source went away: drop its tabs. */
  const dropConnTabs = (connId: string) => {
    const { tabs, activeKey } = latest.current;
    for (const t of tabs.filter((t) => tabConnId(t) === connId)) {
      openTxns.current.delete(t.key);
      unsaved.current.delete(t.key);
    }
    const next = afterDrop(tabs, activeKey, connId);
    setTabs(next.rest);
    if (next.activeChanged) {
      setActiveKey(next.activeKey);
      onActiveChanged();
    }
  };

  const applyTableAction = (connId: string, schema: string, table: string, action: TableAction) => {
    const next = afterTableAction(latest.current.tabs, latest.current.activeKey, connId, schema, table, action);
    setTabs(next.rest);
    if (next.activeChanged) {
      setActiveKey(next.activeKey);
      onActiveChanged();
    }
  };

  const applySchemaDrop = (connId: string, schema: string) => {
    const next = afterSchemaDrop(latest.current.tabs, latest.current.activeKey, connId, schema);
    setTabs(next.rest);
    if (next.activeChanged) {
      setActiveKey(next.activeKey);
      onActiveChanged();
    }
  };

  /** A dropped routine's tab goes, whatever it held. */
  const routineDropped = (connId: string, schema: string, routineKind: RoutineKind, name: string) => closeNow([routineKey(connId, schema, routineKind, name)]);

  return {
    openRoutine,
    routineSaved,
    routineDropped,
    applySchemaDrop,
    applyTableAction,
    tabs,
    activeKey,
    activeTab,
    activeConnId: tabConnId(activeTab),
    setActiveKey,
    setTableView,
    openTable,
    openColumnAction,
    clearColumnRequest,
    openDiagram,
    openCollection,
    openRedis,
    openCompare,
    openConsole,
    openHistory,
    closeTabs,
    pendingClose,
    cancelClose,
    confirmClose,
    confirmLosing,
    hasUnsaved,
    guardAll,
    setTxn,
    setUnsaved,
    setRunning,
    dropConnTabs,
  };
}
