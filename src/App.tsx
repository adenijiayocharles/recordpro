import { lazy, Suspense, useCallback, useEffect, useLayoutEffect, useRef, useState } from "react";
import { open } from "@tauri-apps/plugin-dialog";
import { ConfirmDialog } from "./components/ConfirmDialog";
import { ConnectDialog } from "./components/ConnectDialog";
import { SearchDialog } from "./components/SearchDialog";
import { ErrorBoundary } from "./components/ErrorBoundary";
import type { Target } from "./lib/search";
import { SettingsDialog } from "./components/SettingsDialog";
import { getSettings, useSettings } from "./lib/settings";
import { bindingFor, matches } from "./lib/keymap";
import { markProduction, setProductionAsker } from "./lib/production";
import { ContextMenu, type MenuItem } from "./components/ContextMenu";
import { ExportDialog, type ExportSource } from "./components/ExportDialog";
import { Explorer } from "./components/Explorer";
import { Header } from "./components/Header";
import { HistoryView } from "./components/HistoryView";
import { Icon, PATHS } from "./components/Icon";
import { StatusBar } from "./components/StatusBar";
import { TableView } from "./components/TableView";
import { ToolRail } from "./components/ToolRail";
import { defaultSchema } from "./lib/defaultSchema";
import { Welcome } from "./components/Welcome";
import { api, blankConfig, errorMessage, type ConnectionConfig, type HistoryEntry, type Opened, type Secrets } from "./lib/api";
import type { Conn, Status, Tab, TableViewMode } from "./lib/types";
import { Button } from "./components/ui";

// Screens that are not needed to start working load when they are first opened.
const ConsoleView = lazy(() => import("./components/ConsoleView").then((m) => ({ default: m.ConsoleView })));
const ImportDialog = lazy(() => import("./components/ImportDialog").then((m) => ({ default: m.ImportDialog })));
const CompareView = lazy(() => import("./components/CompareView").then((m) => ({ default: m.CompareView })));
const RedisView = lazy(() => import("./components/RedisView").then((m) => ({ default: m.RedisView })));
const CollectionView = lazy(() => import("./components/CollectionView").then((m) => ({ default: m.CollectionView })));
const DiagramView = lazy(() => import("./components/DiagramView").then((m) => ({ default: m.DiagramView })));

const HISTORY_TAB: Tab = { key: "history", kind: "history", title: "History" };

/** One tab's page. If it fails to draw, only this tab shows the message and the others keep working. */
function TabPane({ hidden, title, children }: { hidden: boolean; title: string; children: React.ReactNode }) {
  return (
    <div className="tab-pane" hidden={hidden}>
      <ErrorBoundary what={`the ${title} tab`}>{children}</ErrorBoundary>
    </div>
  );
}

export default function App() {
  const [saved, setSaved] = useState<ConnectionConfig[]>([]);
  const [conns, setConns] = useState<Conn[]>([]);
  const [tabs, setTabs] = useState<Tab[]>([]);
  const [activeKey, setActiveKey] = useState<string | null>(null);
  const [dialog, setDialog] = useState<{ editing: ConnectionConfig | null } | null>(null);
  const [settingsOpen, setSettingsOpen] = useState(false);
  const [searchOpen, setSearchOpen] = useState(false);
  /** Consoles with a manual transaction open, and a close waiting for a yes. */
  const openTxns = useRef(new Set<string>());
  const [pendingClose, setPendingClose] = useState<{ keys: string[]; keep?: string } | null>(null);
  const { historyDays } = useSettings();

  // Trim old history to the chosen length at start and whenever the choice changes.
  useEffect(() => {
    void api.historyKeep(historyDays).catch(() => {});
  }, [historyDays]);

  // Shortcuts that work anywhere. They read the latest openHistory through a ref, because that function is made fresh each render.
  const historyRef = useRef<() => void>(() => {});
  useEffect(() => {
    // Pressing Shift twice quickly opens Search everywhere; any other key in between spoils it.
    let lastShift = 0;
    const onKey = (e: KeyboardEvent) => {
      const keys = getSettings().keys;
      if (e.key === "Shift") {
        if (!e.repeat) {
          const now = Date.now();
          if (now - lastShift < 400) {
            lastShift = 0;
            setSearchOpen(true);
          } else lastShift = now;
        }
        return;
      }
      lastShift = 0;
      if (matches(e, bindingFor("search", keys))) {
        e.preventDefault();
        setSearchOpen(true);
      } else if (matches(e, bindingFor("settings", keys))) {
        e.preventDefault();
        setSettingsOpen(true);
      } else if (matches(e, bindingFor("history", keys))) {
        e.preventDefault();
        historyRef.current();
      }
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, []);
  const [removing, setRemoving] = useState<ConnectionConfig | null>(null);
  const [importing, setImporting] = useState<{ conn: Conn; schema: string; table: string } | null>(null);
  const [importTick, setImportTick] = useState(0);
  const [exporting, setExporting] = useState<{ conn: Conn; source: ExportSource } | null>(null);
  const [status, setStatus] = useState<Status>({});
  const [notice, setNotice] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);

  // Anything that fails outside a component's own handling (a promise nobody caught, an error in an
  // event handler) is shown in the banner and logged, instead of vanishing.
  useEffect(() => {
    const onRejection = (e: PromiseRejectionEvent) => {
      e.preventDefault();
      console.error("RecordPro: unhandled rejection", e.reason);
      setNotice(`Something went wrong: ${errorMessage(e.reason)}`);
    };
    const onError = (e: ErrorEvent) => {
      // Browsers raise this one when a resize is slower than a frame; it is harmless.
      if (e.message.startsWith("ResizeObserver loop")) return;
      console.error("RecordPro: unexpected error", e.error ?? e.message);
      setNotice(`Unexpected error: ${e.message}`);
    };
    window.addEventListener("unhandledrejection", onRejection);
    window.addEventListener("error", onError);
    return () => {
      window.removeEventListener("unhandledrejection", onRejection);
      window.removeEventListener("error", onError);
    };
  }, []);

  const [connecting, setConnecting] = useState<Set<string>>(new Set());
  const [canRun, setCanRun] = useState(false);
  const runRef = useRef<(() => void) | null>(null);
  const consoles = useRef(0);
  /** A write waiting for a yes on a production data source. */
  const [prodAsk, setProdAsk] = useState<{ what: string; answer: (yes: boolean) => void } | null>(null);

  // Tell the write guard which sources are production, and give it a way to ask.
  useEffect(() => {
    conns.forEach((c) => markProduction(c.id, c.config.advanced.production));
  }, [conns]);
  useEffect(() => {
    setProductionAsker((what) => new Promise<boolean>((resolve) => setProdAsk({ what, answer: resolve })));
    return () => setProductionAsker(null);
  }, []);

  useEffect(() => {
    api.listConnections().then(setSaved).catch((e) => setNotice(`Could not read your saved data sources: ${errorMessage(e)}`));
  }, []);

  const registerRun = useCallback((fn: (() => void) | null) => {
    runRef.current = fn;
    setCanRun(fn !== null);
  }, []);

  const activeTab = tabs.find((t) => t.key === activeKey) ?? null;
  const tabConnId = activeTab && activeTab.kind !== "history" && activeTab.kind !== "compare" ? activeTab.connId : null;
  const activeConn = conns.find((c) => c.id === tabConnId) ?? conns[conns.length - 1] ?? null;
  // Consoles, diagrams and compare are SQL tools.
  const isSql = (c: Conn) => c.config.driver !== "mongodb" && c.config.driver !== "redis";
  const sqlConns = conns.filter(isSql);
  const sqlConn = activeConn && isSql(activeConn) ? activeConn : null;

  const toConn = (opened: Opened, config: ConnectionConfig, sample = false): Conn => ({
    id: opened.id,
    config,
    sample,
    version: opened.schema.version,
    schema: opened.schema,
  });

  // Ids being connected right now. A second request for the same source (a double click, a search
  // result chosen twice) must not open a second connection while the first is still starting.
  const connectingNow = useRef(new Set<string>());
  const connectConfig = async (config: ConnectionConfig): Promise<Conn | null> => {
    const existing = conns.find((c) => c.id === config.id);
    if (existing) return existing;
    if (connectingNow.current.has(config.id)) return null;
    connectingNow.current.add(config.id);
    setConnecting((s) => new Set(s).add(config.id));
    setNotice(null);
    try {
      const conn = toConn(await api.connect(config.id), config);
      setConns((cs) => [...cs.filter((c) => c.id !== conn.id), conn]);
      return conn;
    } catch (e) {
      setNotice(`Could not connect to ${config.name}: ${errorMessage(e)}`);
      return null;
    } finally {
      connectingNow.current.delete(config.id);
      setConnecting((s) => {
        const next = new Set(s);
        next.delete(config.id);
        return next;
      });
    }
  };

  /** Run a Welcome-screen action, showing any failure in the banner. */
  const guarded = async (action: () => Promise<void>) => {
    setBusy(true);
    setNotice(null);
    try {
      await action();
    } catch (e) {
      setNotice(errorMessage(e));
    } finally {
      setBusy(false);
    }
  };

  const openSample = () =>
    guarded(async () => {
      if (conns.some((c) => c.id === "sample")) return;
      const config = { ...blankConfig("sqlite"), id: "sample", name: "sample" };
      const conn = toConn(await api.openSample(), config, true);
      setConns((cs) => [...cs, conn]);
    });

  const openFilePicker = () =>
    guarded(async () => {
      const picked = await open({
        multiple: false,
        directory: false,
        filters: [
          { name: "SQLite database", extensions: ["sqlite", "sqlite3", "db", "db3", "s3db", "sl3"] },
          { name: "All files", extensions: ["*"] },
        ],
      });
      if (typeof picked !== "string") return;
      let config = saved.find((c) => c.driver === "sqlite" && c.file === picked);
      if (!config) {
        config = await api.addSqliteFile(picked);
        setSaved((s) => [...s, config!]);
      }
      const conn = await connectConfig(config);
      if (conn) openConsole(conn, "", false);
    });

  const openSaved = (config: ConnectionConfig) =>
    guarded(async () => {
      await connectConfig(config);
    });

  // ---- tabs ----

  const openTab = useCallback((tab: Tab) => {
    setTabs((ts) => (ts.some((t) => t.key === tab.key) ? ts : [...ts, tab]));
    setActiveKey(tab.key);
  }, []);

  const openTable = (conn: Conn, schema: string, table: string, view: TableViewMode = "data") => {
    const key = `${conn.id}/${schema}/${table}`;
    // An open tab switches to the view asked for rather than opening a second one.
    setTabs((ts) => ts.map((t) => (t.kind === "table" && t.key === key ? { ...t, view } : t)));
    openTab({ key, kind: "table", connId: conn.id, schema, table, title: table, view });
  };

  const setTableView = (key: string, view: TableViewMode) =>
    setTabs((ts) => ts.map((t) => (t.kind === "table" && t.key === key ? { ...t, view } : t)));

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

  const compares = useRef(0);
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
  useLayoutEffect(() => {
    historyRef.current = openHistory;
  });

  /** Close several tabs at once. If the open tab goes, `keep` (or the nearest one left) takes its place. */
  const closeTabs = (keys: string[], keep?: string) => {
    if (keys.some((k) => openTxns.current.has(k))) {
      setPendingClose({ keys, keep });
      return;
    }
    closeNow(keys, keep);
  };
  const closeNow = (keys: string[], keep?: string) => {
    const gone = new Set(keys);
    if (gone.size === 0) return;
    gone.forEach((k) => openTxns.current.delete(k));
    for (const t of tabs) {
      // Closing a console closes its pinned connection, rolling back anything left open.
      if (gone.has(t.key) && t.kind === "console") void api.endSession(t.connId, t.key).catch(() => undefined);
    }
    const rest = tabs.filter((t) => !gone.has(t.key));
    setTabs(rest);
    if (activeKey && gone.has(activeKey)) {
      const index = tabs.findIndex((t) => t.key === activeKey);
      const next = (keep && rest.find((t) => t.key === keep)) || rest[Math.min(index, rest.length - 1)];
      setActiveKey(next ? next.key : null);
      setStatus({});
    }
  };
  const closeTab = (key: string) => closeTabs([key]);

  const [tabMenu, setTabMenu] = useState<{ x: number; y: number; key: string } | null>(null);
  const tabMenuItems = (key: string): MenuItem[] => {
    const i = tabs.findIndex((t) => t.key === key);
    const left = tabs.slice(0, i).map((t) => t.key);
    const right = tabs.slice(i + 1).map((t) => t.key);
    const others = [...left, ...right];
    const none = (n: number) => (n === 0 ? "No tabs there" : undefined);
    // closeTab(s) read a ref, but only when the menu item is chosen, never while rendering.
    /* eslint-disable react-hooks/refs */
    return [
      { label: "Close", onSelect: () => closeTab(key) },
      { label: "Close other tabs", disabled: others.length === 0, hint: none(others.length), onSelect: () => closeTabs(others, key) },
      { separator: true },
      { label: "Close tabs to the left", disabled: left.length === 0, hint: none(left.length), onSelect: () => closeTabs(left, key) },
      { label: "Close tabs to the right", disabled: right.length === 0, hint: none(right.length), onSelect: () => closeTabs(right, key) },
    ];
    /* eslint-enable react-hooks/refs */
  };

  const dropConn = (id: string) => {
    const rest = tabs.filter((t) => t.kind === "history" || t.kind === "compare" || t.connId !== id);
    setConns((cs) => cs.filter((c) => c.id !== id));
    setTabs(rest);
    if (activeTab && activeTab.kind !== "history" && activeTab.kind !== "compare" && activeTab.connId === id) {
      setActiveKey(rest.length ? rest[rest.length - 1].key : null);
      setStatus({});
    }
  };

  // ---- data sources ----

  const disconnect = async (conn: Conn) => {
    await api.disconnect(conn.id).catch(() => undefined);
    dropConn(conn.id);
  };

  const refresh = async (conn: Conn) => {
    try {
      const schema = await api.getSchema(conn.id);
      setConns((cs) => cs.map((c) => (c.id === conn.id ? { ...c, schema, version: schema.version } : c)));
    } catch (e) {
      setNotice(`Could not refresh ${conn.config.name}: ${errorMessage(e)}`);
    }
  };

  const save = async (config: ConnectionConfig, secrets: Secrets): Promise<{ id: string; error: string | null }> => {
    const was = conns.find((c) => c.id === config.id);
    const stored = await api.saveConnection(config, secrets);
    setSaved((s) => (s.some((c) => c.id === stored.id) ? s.map((c) => (c.id === stored.id ? stored : c)) : [...s, stored]));
    if (was) await disconnect(was);
    setNotice(null);
    try {
      const conn = toConn(await api.connect(stored.id), stored);
      setConns((cs) => [...cs.filter((c) => c.id !== conn.id), conn]);
      setDialog(null);
      if (!was && stored.driver !== "mongodb" && stored.driver !== "redis") openConsole(conn, "", false);
      return { id: stored.id, error: null };
    } catch (e) {
      return { id: stored.id, error: errorMessage(e) };
    }
  };

  const remove = async (config: ConnectionConfig) => {
    setRemoving(null);
    try {
      await api.removeConnection(config.id);
      dropConn(config.id);
      setSaved((s) => s.filter((c) => c.id !== config.id));
    } catch (e) {
      setNotice(`Could not remove ${config.name}: ${errorMessage(e)}`);
    }
  };

  const openFromHistory = (entry: HistoryEntry, run: boolean) => {
    const conn = conns.find((c) => c.config.name === entry.connection);
    if (conn) openConsole(conn, entry.sql, run);
  };

  const closeEl = pendingClose && (
    <ConfirmDialog
      title="Close with an open transaction?"
      message="A console has changes that are not committed. Closing it rolls them back."
      confirmLabel="Roll back and close"
      onCancel={() => setPendingClose(null)}
      onConfirm={() => {
        const p = pendingClose;
        setPendingClose(null);
        p.keys.forEach((k) => openTxns.current.delete(k));
        closeNow(p.keys, p.keep);
      }}
    />
  );
  /** Open what a search result points at. Shift opens a table on its structure. */
  const openFromSearch = (t: Target, shift: boolean) => {
    setSearchOpen(false);
    if (t.kind === "table" || t.kind === "column") {
      const conn = conns.find((c) => c.id === t.connId);
      if (!conn) return;
      if (conn.config.driver === "mongodb") openCollection(conn, t.schema, t.table);
      else if (conn.config.driver === "redis") openRedis(conn, t.schema, t.table);
      else openTable(conn, t.schema, t.table, shift ? "structure" : "data");
    } else if (t.kind === "file") {
      const config = saved.find((c) => c.id === t.configId);
      if (!config) return;
      const open = conns.find((c) => c.id === config.id);
      if (open) {
        const tab = tabs.find((x) => "connId" in x && x.connId === open.id);
        if (tab) setActiveKey(tab.key);
        else if (isSql(open)) openConsole(open, "", false);
      } else void connectConfig(config);
    } else if (t.id === "settings") setSettingsOpen(true);
    else if (t.id === "history") openHistory();
    else if (t.id === "add") setDialog({ editing: null });
    else if (sqlConn) {
      if (t.id === "console") openConsole(sqlConn, "", false);
      else if (t.id === "compare") openCompare(sqlConn);
      else if (t.id === "diagram") {
        const s = activeTab?.kind === "table" || activeTab?.kind === "diagram" ? activeTab.schema : defaultSchema(sqlConn.schema)?.name;
        if (s) openDiagram(sqlConn, s);
      }
    }
  };

  const searchEl = searchOpen && <SearchDialog conns={conns} saved={saved} sqlOpen={sqlConn !== null} onOpen={openFromSearch} onClose={() => setSearchOpen(false)} />;
  const settingsEl = settingsOpen && <SettingsDialog onClose={() => setSettingsOpen(false)} />;
  const dialogEl = dialog && (
    <ConnectDialog
      editing={dialog.editing}
      connected={!!dialog.editing && conns.some((c) => c.id === dialog.editing!.id)}
      onClose={() => setDialog(null)}
      onSave={save}
    />
  );
  const prodEl = prodAsk && (
    <ConfirmDialog
      title="Change a production data source?"
      message={`You are about to ${prodAsk.what} on a data source marked as production.`}
      confirmLabel="Continue"
      onCancel={() => {
        prodAsk.answer(false);
        setProdAsk(null);
      }}
      onConfirm={() => {
        prodAsk.answer(true);
        setProdAsk(null);
      }}
    />
  );
  const confirmEl = removing && (
    <ConfirmDialog
      title={`Remove ${removing.name}?`}
      message="This deletes the saved data source and its password from the macOS Keychain. The database itself is not touched."
      confirmLabel="Remove"
      onConfirm={() => remove(removing)}
      onCancel={() => setRemoving(null)}
    />
  );

  const importEl = importing && (
    <Suspense fallback={null}>
    <ImportDialog
      conn={importing.conn}
      schema={importing.schema}
      table={importing.table}
      onClose={() => setImporting(null)}
      onImported={() => {
        setImportTick((n) => n + 1);
        void refresh(importing.conn);
      }}
    />
    </Suspense>
  );
  const exportEl = exporting && <ExportDialog conn={exporting.conn} source={exporting.source} onClose={() => setExporting(null)} />;

  if (conns.length === 0) {
    return (
      <>
        <Welcome
          saved={saved}
          error={notice}
          busy={busy || connecting.size > 0}
          onNewSource={() => setDialog({ editing: null })}
          onOpenFile={openFilePicker}
          onOpenSample={openSample}
          onOpenSaved={openSaved}
          onRemove={setRemoving}
          onSettings={() => setSettingsOpen(true)}
        />
        {settingsEl}
        {searchEl}
        {dialogEl}
        {confirmEl}
{exportEl}
{importEl}
      </>
    );
  }

  const icon = (t: Tab) => (t.kind === "table" ? PATHS.table : t.kind === "console" ? PATHS.console : t.kind === "diagram" ? PATHS.diagram : t.kind === "compare" ? PATHS.compare : t.kind === "collection" ? PATHS.document : t.kind === "redis" ? PATHS.key : PATHS.history);

  return (
    <div className="app">
      <Header conn={activeConn} onRun={activeTab?.kind === "console" && canRun ? () => runRef.current?.() : null} onSettings={() => setSettingsOpen(true)} onSearch={() => setSearchOpen(true)} />
      {settingsEl}
      {searchEl}
      {closeEl}
      <div className="workspace">
        <ToolRail
          historyActive={activeTab?.kind === "history"}
          onHistory={openHistory}
          compareActive={activeTab?.kind === "compare"}
          onCompare={sqlConn ? () => openCompare(sqlConn) : null}
          diagramActive={activeTab?.kind === "diagram"}
          onDiagram={
            sqlConn
              ? () => {
                  const s = activeTab?.kind === "table" || activeTab?.kind === "diagram" ? activeTab.schema : defaultSchema(sqlConn.schema)?.name;
                  if (s) openDiagram(sqlConn, s);
                }
              : null
          }
        />
        <Explorer
          saved={saved}
          conns={conns}
          connecting={connecting}
          activeTable={
            activeTab?.kind === "table"
              ? { connId: activeTab.connId, schema: activeTab.schema, table: activeTab.table }
              : activeTab?.kind === "collection"
                ? { connId: activeTab.connId, schema: activeTab.database, table: activeTab.collection }
                : null
          }
          onOpenCollection={openCollection}
          onOpenRedis={openRedis}
          onOpenTable={openTable}
          onOpenDiagram={openDiagram}
          onCompare={openCompare}
          onImport={(conn, schema, table) => setImporting({ conn, schema, table })}
          onExport={(conn, schema, table) => setExporting({ conn, source: { kind: "table", schema, table, columns: conn.schema.schemas.find((s) => s.name === schema)?.tables.find((t) => t.name === table)?.columns.map((c) => c.name) ?? [] } })}
          onOpenConsole={openConsole}
          onConnect={(c) => void connectConfig(c)}
          onDisconnect={disconnect}
          onRefresh={refresh}
          onEdit={(c) => setDialog({ editing: c })}
          onRemove={setRemoving}
          onAdd={() => setDialog({ editing: null })}
        />
        <main className="main">
          {notice && (
            <div className="banner error notice" role="alert">
              <span>{notice}</span>
              <button type="button" className="icon-btn small" aria-label="Dismiss" onClick={() => setNotice(null)}>
                <Icon d={PATHS.close} size={12} width={2.5} />
              </button>
            </div>
          )}
          {tabs.length > 0 && (
            <div className="tabstrip" role="tablist" aria-label="Open tabs">
              {tabs.map((t) => {
                const active = t.key === activeKey;
                return (
                  <div
                    key={t.key}
                    className={"doc-tab" + (active ? " active" : "")}
                    onContextMenu={(e) => {
                      e.preventDefault();
                      setTabMenu({ x: e.clientX, y: e.clientY, key: t.key });
                    }}
                    ref={active ? (el) => el?.scrollIntoView({ block: "nearest", inline: "nearest" }) : undefined}>
                    <button type="button" role="tab" aria-selected={active} className="doc-tab-main" onClick={() => setActiveKey(t.key)}>
                      <Icon d={icon(t)} size={13} color="var(--text-3)" />
                      {t.title}
                    </button>
                    <button type="button" className="doc-tab-close" aria-label={`Close ${t.title}`} onClick={() => closeTab(t.key)}>
                      <Icon d={PATHS.close} size={12} width={2.5} />
                    </button>
                  </div>
                );
              })}
              {tabMenu && tabs.some((t) => t.key === tabMenu.key) && <ContextMenu x={tabMenu.x} y={tabMenu.y} items={tabMenuItems(tabMenu.key)} onClose={() => setTabMenu(null)} />}
            </div>
          )}
          {tabs.map((t) => {
            const active = t.key === activeKey;
            if (t.kind === "history") {
              return (
                <TabPane key={t.key} hidden={!active} title={t.title}>
                  <HistoryView conns={conns} active={active} onOpen={openFromHistory} />
                </TabPane>
              );
            }
            if (t.kind === "compare") {
              return (
                <TabPane key={t.key} hidden={!active} title={t.title}>
                  <Suspense fallback={null}><CompareView conns={sqlConns} initial={t.left} active={active} onStatus={setStatus} onOpenInEditor={(conn, sql) => openConsole(conn, sql, false)} /></Suspense>
                </TabPane>
              );
            }
            const conn = conns.find((c) => c.id === t.connId);
            if (!conn) return null;
            if (t.kind === "redis") {
              return (
                <TabPane key={t.key} hidden={!active} title={t.title}>
                  <Suspense fallback={null}><RedisView conn={conn} db={t.db} pattern={t.pattern} active={active} onStatus={setStatus} /></Suspense>
                </TabPane>
              );
            }
            if (t.kind === "collection") {
              return (
                <TabPane key={t.key} hidden={!active} title={t.title}>
                  <Suspense fallback={null}><CollectionView conn={conn} database={t.database} collection={t.collection} active={active} onStatus={setStatus} /></Suspense>
                </TabPane>
              );
            }
            if (t.kind === "console") {
              return (
                <TabPane key={t.key} hidden={!active} title={t.title}>
                  <Suspense fallback={null}>
<ConsoleView
                    conn={conn}
                    initialSql={t.initialSql}
                    autoRun={!!t.autoRun}
                    active={active}
                    onSql={noop}
                    onStatus={setStatus}
                    onOpenHistory={openHistory}
                    session={t.key}
                    onTxn={(open) => (open ? openTxns.current.add(t.key) : openTxns.current.delete(t.key))}
                    onOpenInEditor={(sql) => openConsole(conn, sql, false)}
                    registerRun={registerRun}
                  />
</Suspense>
                </TabPane>
              );
            }
            if (t.kind === "diagram") {
              return (
                <TabPane key={t.key} hidden={!active} title={t.title}>
                  <Suspense fallback={null}><DiagramView conn={conn} schema={t.schema} focus={t.focus} active={active} onStatus={setStatus} onBackToEditor={() => openConsole(conn, "", false)} /></Suspense>
                </TabPane>
              );
            }
            const table = conn.schema.schemas.find((s) => s.name === t.schema)?.tables.find((x) => x.name === t.table);
            return (
              <TabPane key={t.key} hidden={!active} title={t.title}>
                {table ? (
                  <TableView
                    conn={conn}
                    schema={t.schema}
                    table={table}
                    active={active}
                    onStatus={setStatus}
                    view={t.view}
                    onView={(v) => setTableView(t.key, v)}
                    onOpenInEditor={(sql) => openConsole(conn, sql, false)}
                    onSchemaChanged={() => void refresh(conn)}
                    externalReload={importTick}
                  />
                ) : (
                  <div className="main-empty">
                    <strong>{t.table} is gone</strong>
                    <span>It no longer exists in {conn.config.name}. Refresh the explorer or close this tab.</span>
                  </div>
                )}
              </TabPane>
            );
          })}
          {!activeTab && (
            <div className="main-empty">
              <Icon d={PATHS.table} size={32} width={1.5} />
              <strong>{sqlConn || !activeConn ? "Open a table or a console" : activeConn.config.driver === "redis" ? "Open a key group" : "Open a collection"}</strong>
              <span>{sqlConn || !activeConn ? "Pick a table in the Database Explorer, or write SQL in a console." : activeConn.config.driver === "redis" ? "Pick a key group in the Database Explorer to browse its keys." : "Pick a collection in the Database Explorer."}</span>
              {sqlConn && (
                <Button type="button" onClick={() => openConsole(sqlConn, "", false)}>
                  Open query console
                </Button>
              )}
            </div>
          )}
        </main>
      </div>
      <StatusBar conn={activeConn} status={status} />
      {dialogEl}
      {confirmEl}
      {prodEl}
{exportEl}
{importEl}
    </div>
  );
}

const noop = () => undefined;
