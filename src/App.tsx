import { lazy, Suspense, useCallback, useEffect, useRef, useState } from "react";
import { open } from "@tauri-apps/plugin-dialog";
import { ImportConnectionsDialog } from "@/components/dialogs/ImportConnectionsDialog";
import { ConfirmDialog } from "@/components/dialogs/ConfirmDialog";
import { ConnectDialog } from "@/components/dialogs/ConnectDialog";
import { SearchDialog } from "@/components/dialogs/SearchDialog";
import type { Target } from "@/lib/app/search";
import { SettingsDialog } from "@/components/dialogs/SettingsDialog";
import { getSettings, useSettings } from "@/lib/app/settings";
import { markProduction, setProductionAsker } from "@/lib/app/production";
import { ExportDialog, type ExportSource } from "@/components/dialogs/ExportDialog";
import { Explorer } from "@/components/layout/Explorer";
import { Header } from "@/components/layout/Header";
import { Icon, PATHS } from "@/components/common/Icon";
import { StatusBar } from "@/components/layout/StatusBar";
import { CHECK_EVERY_MS, FIRST_CHECK_MS, updater, useUpdate } from "@/lib/app/updater";
import { ToolRail } from "@/components/layout/ToolRail";
import { defaultSchema } from "@/lib/db/defaultSchema";
import { Welcome } from "@/components/layout/Welcome";
import { api, blankConfig, errorMessage, type ConnectionConfig, type HistoryEntry, type Opened, type Secrets, type SchemaInfo } from "@/lib/api";
import type { Conn, Status } from "@/lib/types";
import { Button } from "@/components/common/ui";
import { TabStrip } from "@/components/layout/TabStrip";
import { TabPages } from "@/components/layout/TabPages";
import { useTabs } from "@/lib/hooks/useTabs";
import { useAppMenu } from "@/lib/hooks/useAppMenu";
import { useGlobalErrors } from "@/lib/hooks/useGlobalErrors";
import { useIconTooltips } from "@/lib/hooks/useIconTooltips";
import { useNoBrowserMenu } from "@/lib/hooks/useNoBrowserMenu";
import { useShortcuts } from "@/lib/hooks/useShortcuts";
import type { TableActionName } from "@/components/layout/tableActionItems";
import type { TableInfo } from "@/lib/api";

const NewViewDialog = lazy(() => import("@/components/dialogs/NewViewDialog").then((m) => ({ default: m.NewViewDialog })));
const DropSchemaDialog = lazy(() => import("@/components/dialogs/DropSchemaDialog").then((m) => ({ default: m.DropSchemaDialog })));
const NewSchemaDialog = lazy(() => import("@/components/dialogs/NewSchemaDialog").then((m) => ({ default: m.NewSchemaDialog })));
const ExportSchemaDialog = lazy(() => import("@/components/dialogs/ExportSchemaDialog").then((m) => ({ default: m.ExportSchemaDialog })));
const NewTableDialog = lazy(() => import("@/components/dialogs/NewTableDialog").then((m) => ({ default: m.NewTableDialog })));
const TableActionDialog = lazy(() => import("@/components/dialogs/TableActionDialog").then((m) => ({ default: m.TableActionDialog })));
const ImportDialog = lazy(() => import("@/components/dialogs/ImportDialog").then((m) => ({ default: m.ImportDialog })));

export default function App() {
  const [saved, setSaved] = useState<ConnectionConfig[]>([]);
  const [conns, setConns] = useState<Conn[]>([]);
  const [importingConns, setImportingConns] = useState(false);
  const [dialog, setDialog] = useState<{ editing: ConnectionConfig | null } | null>(null);
  const [settingsOpen, setSettingsOpen] = useState(false);
  const [settingsAt, setSettingsAt] = useState<"updates" | undefined>();
  const [updateAsk, setUpdateAsk] = useState(false);
  const update = useUpdate();
  const [searchOpen, setSearchOpen] = useState(false);
  const { historyDays } = useSettings();

  // Look for a new version shortly after start and every few hours, while the setting is on. A dev build is not an installed app, so it never does.
  useEffect(() => {
    if (import.meta.env.DEV) return;
    return updater.schedule(() => getSettings().autoUpdate, { first: FIRST_CHECK_MS, every: CHECK_EVERY_MS });
  }, []);

  // Trim old history to the chosen length at start and whenever the choice changes.
  useEffect(() => {
    void api.historyKeep(historyDays).catch(() => {});
  }, [historyDays]);

  const [removing, setRemoving] = useState<ConnectionConfig | null>(null);
  const [importing, setImporting] = useState<{ conn: Conn; schema: string; table: string } | null>(null);
  const [creating, setCreating] = useState<{ conn: Conn; schema: string } | null>(null);
  const [creatingSchema, setCreatingSchema] = useState<Conn | null>(null);
  const [droppingSchema, setDroppingSchema] = useState<{ conn: Conn; schema: SchemaInfo } | null>(null);
  const [scripting, setScripting] = useState<{ conn: Conn; schema: string } | null>(null);
  const [creatingView, setCreatingView] = useState<{ conn: Conn; schema: string } | null>(null);
  const [importTick, setImportTick] = useState(0);
  const [acting, setActing] = useState<{ conn: Conn; schema: string; table: TableInfo; action: TableActionName } | null>(null);
  const [exporting, setExporting] = useState<{ conn: Conn; source: ExportSource } | null>(null);
  const [status, setStatus] = useState<Status>({});
  const {
    tabs,
    activeKey,
    activeTab,
    activeConnId,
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
    applyTableAction,
    applySchemaDrop,
    pendingClose,
    cancelClose,
    confirmClose,
    setTxn,
    dropConnTabs,
  } = useTabs(() => setStatus({}));
  useShortcuts({ search: () => setSearchOpen(true), settings: () => setSettingsOpen(true), history: openHistory });
  const [notice, setNotice] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);

  useGlobalErrors(setNotice);
  useIconTooltips();
  useNoBrowserMenu();

  const [connecting, setConnecting] = useState<Set<string>>(new Set());
  const [canRun, setCanRun] = useState(false);
  const runRef = useRef<(() => void) | null>(null);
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

  const activeConn = conns.find((c) => c.id === activeConnId) ?? conns[conns.length - 1] ?? null;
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

  useAppMenu({
    "new-source": () => setDialog({ editing: null }),
    "open-file": () => void openFilePicker(),
    import: () => setImportingConns(true),
    settings: () => setSettingsOpen(true),
    "close-tab": () => {
      if (activeKey) closeTabs([activeKey]);
    },
  });

  const openSaved = (config: ConnectionConfig) =>
    guarded(async () => {
      await connectConfig(config);
    });

  const dropConn = (id: string) => {
    setConns((cs) => cs.filter((c) => c.id !== id));
    dropConnTabs(id);
  };

  // ---- data sources ----

  const disconnect = async (conn: Conn) => {
    await api.disconnect(conn.id).catch(() => undefined);
    dropConn(conn.id);
  };

  /** `then` runs with the new schema in the same render, so tabs never show the two out of step. */
  const refresh = async (conn: Conn, then?: () => void) => {
    try {
      const schema = await api.getSchema(conn.id);
      setConns((cs) => cs.map((c) => (c.id === conn.id ? { ...c, schema, version: schema.version } : c)));
    } catch (e) {
      setNotice(`Could not refresh ${conn.config.name}: ${errorMessage(e)}`);
    }
    then?.();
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
      onCancel={cancelClose}
      onConfirm={confirmClose}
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
  const settingsEl = settingsOpen && (
    <SettingsDialog
      section={settingsAt}
      onInstall={() => setUpdateAsk(true)}
      onClose={() => {
        setSettingsOpen(false);
        setSettingsAt(undefined);
      }}
    />
  );
  const updateEl = updateAsk && update.phase === "available" && (
    <ConfirmDialog
      title={`Install RecordPro ${update.version}?`}
      message="RecordPro downloads the update and restarts. Open consoles with an uncommitted transaction and edits you have not saved are lost, so finish those first."
      confirmLabel="Install and restart"
      confirmVariant="primary"
      onCancel={() => setUpdateAsk(false)}
      onConfirm={() => {
        setUpdateAsk(false);
        void updater.install();
      }}
    />
  );
  const importConnsEl = importingConns && (
    <ImportConnectionsDialog
      onClose={() => setImportingConns(false)}
      onImported={(added) => {
        setSaved((s) => [...s, ...added]);
        setNotice(`Imported ${added.length} ${added.length === 1 ? "connection" : "connections"}. Open Edit on each to enter its password.`);
      }}
    />
  );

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

  const newTableEl = creating && (
    <Suspense fallback={null}>
      <NewTableDialog
        conn={creating.conn}
        schema={creating.schema}
        onClose={() => setCreating(null)}
        onCreated={(table) => {
          const { conn, schema } = creating;
          setCreating(null);
          void refresh(conn).then(() => openTable(conn, schema, table, "structure"));
        }}
      />
    </Suspense>
  );
  const newViewEl = creatingView && (
    <Suspense fallback={null}>
      <NewViewDialog
        conn={creatingView.conn}
        schema={creatingView.schema}
        onClose={() => setCreatingView(null)}
        onCreated={(view) => {
          const { conn, schema } = creatingView;
          setCreatingView(null);
          void refresh(conn, () => openTable(conn, schema, view, "data"));
        }}
      />
    </Suspense>
  );
  const newSchemaEl = creatingSchema && (
    <Suspense fallback={null}>
      <NewSchemaDialog
        conn={creatingSchema}
        onClose={() => setCreatingSchema(null)}
        onCreated={() => {
          setCreatingSchema(null);
          void refresh(creatingSchema);
        }}
      />
    </Suspense>
  );
  const dropSchemaEl = droppingSchema && (
    <Suspense fallback={null}>
      <DropSchemaDialog
        conn={droppingSchema.conn}
        schema={droppingSchema.schema}
        onClose={() => setDroppingSchema(null)}
        onDone={() => {
          const { conn, schema } = droppingSchema;
          setDroppingSchema(null);
          void refresh(conn, () => applySchemaDrop(conn.id, schema.name));
        }}
      />
    </Suspense>
  );
  const exportSchemaEl = scripting && (
    <Suspense fallback={null}>
      <ExportSchemaDialog conn={scripting.conn} schema={scripting.schema} onClose={() => setScripting(null)} />
    </Suspense>
  );
  const tableActionEl = acting && (
    <Suspense fallback={null}>
      <TableActionDialog
        conn={acting.conn}
        schema={acting.schema}
        table={acting.table.name}
        isView={acting.table.kind === "view"}
        action={acting.action}
        onClose={() => setActing(null)}
        onDone={(change) => {
          const { conn, schema, table } = acting;
          setActing(null);
          void refresh(conn, () => applyTableAction(conn.id, schema, table.name, change));
        }}
      />
    </Suspense>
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
          onEdit={(c) => setDialog({ editing: c })}
          onImportConnections={() => setImportingConns(true)}
          onSettings={() => setSettingsOpen(true)}
        />
        {settingsEl}
        {updateEl}
        {searchEl}
        {dialogEl}
        {importConnsEl}
        {confirmEl}
{exportEl}
{importEl}
      </>
    );
  }

  return (
    <div className="app">
      <Header conn={activeConn} onRun={activeTab?.kind === "console" && canRun ? () => runRef.current?.() : null} onSettings={() => setSettingsOpen(true)} onSearch={() => setSearchOpen(true)} />
      {settingsEl}
      {searchEl}
      {closeEl}
      <div className="workspace">
        <ToolRail
          explorerActive={activeTab?.kind !== "history" && activeTab?.kind !== "compare"}
          historyActive={activeTab?.kind === "history"}
          onHistory={openHistory}
          compareActive={activeTab?.kind === "compare"}
          onCompare={sqlConn ? () => openCompare(sqlConn) : null}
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
          onColumnAction={openColumnAction}
          onOpenDiagram={openDiagram}
          onCompare={openCompare}
          onImport={(conn, schema, table) => setImporting({ conn, schema, table })}
          onNewTable={(conn, schema) => setCreating({ conn, schema })}
          onNewView={(conn, schema) => setCreatingView({ conn, schema })}
          onNewSchema={setCreatingSchema}
          onDropSchema={(conn, schema) => setDroppingSchema({ conn, schema })}
          onExportSchema={(conn, schema) => setScripting({ conn, schema })}
          onTableAction={(conn, schema, table, action) => setActing({ conn, schema, table, action })}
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
          <TabStrip tabs={tabs} activeKey={activeKey} onSelect={setActiveKey} onClose={closeTabs} />
          <TabPages
            tabs={tabs}
            activeKey={activeKey}
            conns={conns}
            sqlConns={sqlConns}
            importTick={importTick}
            onStatus={setStatus}
            onTableView={setTableView}
            onColumnRequestDone={clearColumnRequest}
            onOpenTable={openTable}
            onOpenConsole={openConsole}
            onOpenHistory={openHistory}
            onOpenFromHistory={openFromHistory}
            onRefresh={(c) => void refresh(c)}
            onTxn={setTxn}
            registerRun={registerRun}
          />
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
      <StatusBar
        conn={activeConn}
        tab={activeTab}
        status={status}
        onInstallUpdate={() => setUpdateAsk(true)}
        onUpdateProblem={() => {
          setSettingsAt("updates");
          setSettingsOpen(true);
        }}
      />
      {updateEl}
      {dialogEl}
      {confirmEl}
      {exportEl}
      {importEl}
      {newTableEl}
      {newViewEl}
      {newSchemaEl}
      {exportSchemaEl}
      {tableActionEl}
      {dropSchemaEl}
      {/* Last, so it sits over whichever dialog asked to change a production source. */}
      {prodEl}
    </div>
  );
}

