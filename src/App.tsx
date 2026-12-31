import { sourceColor } from "@/lib/app/sourceColor";
import { keepSystemTables, withSchema } from "@/lib/db/systemSchemas";
import { lazy, Suspense, useCallback, useEffect, useRef, useState } from "react";
import { open } from "@tauri-apps/plugin-dialog";
import { ImportConnectionsDialog } from "@/components/dialogs/ImportConnectionsDialog";
import { ConfirmDialog } from "@/components/dialogs/ConfirmDialog";
import { ConnectDialog } from "@/components/dialogs/ConnectDialog";
import { SearchDialog } from "@/components/dialogs/SearchDialog";
import type { Target } from "@/lib/app/search";
import { SettingsDialog } from "@/components/dialogs/SettingsDialog";
import { getSettings, saveSettings, stepZoom, useSettings } from "@/lib/app/settings";
import { markProduction, setProductionAsker } from "@/lib/app/production";
import { ExportDialog } from "@/components/dialogs/ExportDialog";
import { Explorer } from "@/components/layout/Explorer";
import { Header } from "@/components/layout/Header";
import { Icon, PATHS } from "@/components/common/Icon";
import { StatusBar } from "@/components/layout/StatusBar";
import { CHECK_EVERY_MS, FIRST_CHECK_MS, updateFromMenu, updater, useUpdate } from "@/lib/app/updater";
import { ToolRail } from "@/components/layout/ToolRail";
import { defaultSchema } from "@/lib/db/defaultSchema";
import { Welcome } from "@/components/layout/Welcome";
import { api, blankConfig, errorMessage, type ConnectionConfig, type HistoryEntry, type Opened, type Secrets } from "@/lib/api";
import type { Conn, Status } from "@/lib/types";
import { Button } from "@/components/common/ui";
import { TabStrip } from "@/components/layout/TabStrip";
import { TabPages } from "@/components/layout/TabPages";
import { useTabs } from "@/lib/hooks/useTabs";
import { useAiActivity } from "@/lib/hooks/useAiActivity";
import { useDialogs } from "@/lib/hooks/useDialogs";
import { useCloseGuard } from "@/lib/hooks/useCloseGuard";
import { historyTarget } from "@/lib/app/historyTarget";
import { useAppMenu } from "@/lib/hooks/useAppMenu";
import { useGlobalErrors } from "@/lib/hooks/useGlobalErrors";
import { useIconTooltips } from "@/lib/hooks/useIconTooltips";
import { useNoBrowserMenu } from "@/lib/hooks/useNoBrowserMenu";
import { useKeyboardMenu } from "@/lib/hooks/useKeyboardMenu";
import { useShortcuts } from "@/lib/hooks/useShortcuts";
import { secretStore } from "@/lib/app/platform";

const DropRoutineDialog = lazy(() => import("@/components/routines/DropRoutineDialog").then((m) => ({ default: m.DropRoutineDialog })));
const NewViewDialog = lazy(() => import("@/components/dialogs/NewViewDialog").then((m) => ({ default: m.NewViewDialog })));
const DropSchemaDialog = lazy(() => import("@/components/dialogs/DropSchemaDialog").then((m) => ({ default: m.DropSchemaDialog })));
const NewSchemaDialog = lazy(() => import("@/components/dialogs/NewSchemaDialog").then((m) => ({ default: m.NewSchemaDialog })));
const ExportSchemaDialog = lazy(() => import("@/components/dialogs/ExportSchemaDialog").then((m) => ({ default: m.ExportSchemaDialog })));
const NewTableDialog = lazy(() => import("@/components/dialogs/NewTableDialog").then((m) => ({ default: m.NewTableDialog })));
const TableActionDialog = lazy(() => import("@/components/dialogs/TableActionDialog").then((m) => ({ default: m.TableActionDialog })));
const AiPanel = lazy(() => import("@/components/dialogs/AiPanel").then((m) => ({ default: m.AiPanel })));
const ImportDialog = lazy(() => import("@/components/dialogs/ImportDialog").then((m) => ({ default: m.ImportDialog })));

export default function App() {
  const { open: dialogs, show, close } = useDialogs();
  const { connect: dialog, settings, remove: removing, importData: importing, newTable: creating, newView: creatingView, newSchema: creatingSchema, dropSchema: droppingSchema, exportSchema: scripting, tableAction: acting, exportData: exporting, production: prodAsk, dropRoutine: droppingRoutine } = dialogs;
  const [saved, setSaved] = useState<ConnectionConfig[]>([]);
  const [conns, setConns] = useState<Conn[]>([]);
  const update = useUpdate();
  const ai = useAiActivity();
  // A query that starts waiting brings the panel up; one already seen does not bring it back.
  const asked = useRef(new Set<string>());
  useEffect(() => {
    const fresh = ai.waiting.filter((w) => !asked.current.has(w.id));
    fresh.forEach((w) => asked.current.add(w.id));
    if (fresh.length > 0) show("ai", true);
  }, [ai.waiting, show]);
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

  const [importTick, setImportTick] = useState(0);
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
    openRoutine,
    routineSaved,
    routineDropped,
    openCompare,
    openConsole,
    openHistory,
    closeTabs,
    applyTableAction,
    applySchemaDrop,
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
  } = useTabs(() => setStatus({}));
  useShortcuts({ search: () => show("search", true), settings: () => show("settings", {}), history: openHistory });
  const [notice, setNotice] = useState<string | null>(null);
  const [savedNote, setSavedNote] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);

  useGlobalErrors(setNotice);
  useIconTooltips();
  useNoBrowserMenu();
  useKeyboardMenu();
  useCloseGuard(hasUnsaved, guardAll);
  // Restarting into an update ends the app without the window's close prompt, so it asks here.
  const mayRestart = () => new Promise<boolean>((resolve) => guardAll(() => resolve(true), () => resolve(false)));

  const [connecting, setConnecting] = useState<Set<string>>(new Set());
  const [canRun, setCanRun] = useState(false);
  const runRef = useRef<(() => void) | null>(null);

  // Tell the write guard which sources are production, and give it a way to ask.
  useEffect(() => {
    conns.forEach((c) => markProduction(c.id, c.config.advanced.production));
  }, [conns]);
  useEffect(() => {
    setProductionAsker((what) => new Promise<boolean>((resolve) => show("production", { what, answer: resolve })));
    return () => setProductionAsker(null);
  }, [show]);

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
    "new-source": () => show("connect", { editing: null }),
    "open-file": () => void openFilePicker(),
    import: () => show("importConnections", true),
    settings: () => show("settings", {}),
    update: () => void updateFromMenu(updater, { ask: () => show("updateAsk", true), showStatus: () => show("settings", { at: "updates" }), mayRestart }),
    "close-tab": () => {
      if (activeKey) closeTabs([activeKey]);
    },
    "zoom-in": () => saveSettings({ ...getSettings(), zoom: stepZoom(getSettings().zoom, 1) }),
    "zoom-out": () => saveSettings({ ...getSettings(), zoom: stepZoom(getSettings().zoom, -1) }),
    "zoom-reset": () => saveSettings({ ...getSettings(), zoom: 100 }),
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
    if (await confirmLosing(conn.id)) await disconnectNow(conn);
  };

  const disconnectNow = async (conn: Conn) => {
    await api.disconnect(conn.id).catch(() => undefined);
    dropConn(conn.id);
  };

  /** `then` runs with the new schema in the same render, so tabs never show the two out of step. */
  const refresh = async (conn: Conn, then?: () => void) => {
    try {
      const schema = await api.getSchema(conn.id);
      setConns((cs) => cs.map((c) => (c.id === conn.id ? { ...c, schema: keepSystemTables(c.config.driver, c.schema, schema), version: schema.version } : c)));
    } catch (e) {
      setNotice(`Could not refresh ${conn.config.name}: ${errorMessage(e)}`);
    }
    then?.();
  };

  /** Saves and changes nothing that is open: a connection keeps what it was opened with. */
  const saveOnly = async (config: ConnectionConfig, secrets: Secrets) => {
    const was = conns.find((c) => c.id === config.id);
    const stored = await api.saveConnection(config, secrets);
    setSaved((s) => s.map((c) => (c.id === stored.id ? stored : c)));
    close("connect");
    setSavedNote(null);
    if (!was) return { id: stored.id, error: null };
    // The name and colour only change how it looks, so those show at once.
    setConns((cs) => cs.map((c) => (c.id === stored.id ? { ...c, config: { ...c.config, name: stored.name, advanced: { ...c.config.advanced, color: stored.advanced.color } } } : c)));
    const waiting = [
      stored.advanced.read_only && !was.config.advanced.read_only && "not read-only",
      stored.advanced.production && !was.config.advanced.production && "not marked as production",
    ].filter(Boolean);
    setSavedNote(
      `${stored.name} was saved. The open connection keeps its old settings: disconnect and connect again to use the new ones.` +
        (waiting.length ? ` It is ${waiting.join(" and ")} until then.` : ""),
    );
    return { id: stored.id, error: null };
  };

  const save = async (config: ConnectionConfig, secrets: Secrets, connect: boolean): Promise<{ id: string; error: string | null }> => {
    if (!connect) return saveOnly(config, secrets);
    setSavedNote(null);
    const was = conns.find((c) => c.id === config.id);
    // Saving reconnects, which closes its tabs. Ask while nothing has changed yet.
    if (was && !(await confirmLosing(was.id))) throw new Error("Nothing was saved.");
    const stored = await api.saveConnection(config, secrets);
    setSaved((s) => (s.some((c) => c.id === stored.id) ? s.map((c) => (c.id === stored.id ? stored : c)) : [...s, stored]));
    if (was) await disconnectNow(was);
    setNotice(null);
    try {
      const conn = toConn(await api.connect(stored.id), stored);
      setConns((cs) => [...cs.filter((c) => c.id !== conn.id), conn]);
      close("connect");
      if (!was && stored.driver !== "mongodb" && stored.driver !== "redis") openConsole(conn, "", false);
      return { id: stored.id, error: null };
    } catch (e) {
      return { id: stored.id, error: errorMessage(e) };
    }
  };

  const remove = async (config: ConnectionConfig) => {
    close("remove");
    if (!(await confirmLosing(config.id))) return;
    try {
      await api.removeConnection(config.id);
      dropConn(config.id);
      setSaved((s) => s.filter((c) => c.id !== config.id));
    } catch (e) {
      setNotice(`Could not remove ${config.name}: ${errorMessage(e)}`);
    }
  };

  const openFromHistory = (entry: HistoryEntry, run: boolean) => {
    const { conn } = historyTarget(entry, conns, saved);
    if (conn) openConsole(conn, entry.sql, run);
  };

  const openFromAi = (sourceId: string, sql: string) =>
    guarded(async () => {
      const config = saved.find((c) => c.id === sourceId);
      const conn = conns.find((c) => c.id === sourceId) ?? (config && (await connectConfig(config)));
      if (!conn) return;
      close("ai");
      openConsole(conn, sql, false);
    });
  const aiEl = dialogs.ai && (
    <Suspense fallback={null}>
      <AiPanel state={ai} onOpen={(id, sql) => void openFromAi(id, sql)} onClose={() => close("ai")} />
    </Suspense>
  );

  const closeEl = pendingClose && (
    <ConfirmDialog
      title={pendingClose.edits ? "Discard unsaved changes?" : pendingClose.txn ? "Close with an open transaction?" : "Close with a routine running?"}
      message={[
        pendingClose.txn && "A console has changes that are not committed. Closing it rolls them back.",
        pendingClose.edits && "A tab has edits or changes that have not been applied. They will be lost.",
        pendingClose.running && "A routine is still running. Closing stops it.",
      ]
        .filter(Boolean)
        .join(" ")}
      confirmLabel={pendingClose.txn ? (pendingClose.edits ? "Roll back and discard" : "Roll back and close") : pendingClose.edits ? "Discard changes" : "Stop and close"}
      onCancel={cancelClose}
      onConfirm={confirmClose}
    />
  );
  /** Open what a search result points at. Shift opens a table on its structure. */
  const openFromSearch = (t: Target, shift: boolean) => {
    close("search");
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
    } else if (t.id === "settings") show("settings", {});
    else if (t.id === "history") openHistory();
    else if (t.id === "add") show("connect", { editing: null });
    else if (sqlConn) {
      if (t.id === "console") openConsole(sqlConn, "", false);
      else if (t.id === "compare") openCompare(sqlConn);
      else if (t.id === "diagram") {
        const s = activeTab?.kind === "table" || activeTab?.kind === "diagram" ? activeTab.schema : defaultSchema(sqlConn.schema)?.name;
        if (s) openDiagram(sqlConn, s);
      }
    }
  };

  const searchEl = dialogs.search && <SearchDialog conns={conns} saved={saved} sqlOpen={sqlConn !== null} onOpen={openFromSearch} onClose={() => close("search")} />;
  const settingsEl = settings && <SettingsDialog section={settings.at} onInstall={() => show("updateAsk", true)} onClose={() => close("settings")} />;
  const updateEl = dialogs.updateAsk && update.phase === "available" && (
    <ConfirmDialog
      title={`Install RecordPro ${update.version}?`}
      message="RecordPro downloads the update and restarts. If a console has an uncommitted transaction or a tab has unsaved edits when the download finishes, it asks before restarting."
      confirmLabel="Install and restart"
      confirmVariant="primary"
      onCancel={() => close("updateAsk")}
      onConfirm={() => {
        close("updateAsk");
        void updater.install(mayRestart);
      }}
    />
  );
  const importConnsEl = dialogs.importConnections && (
    <ImportConnectionsDialog
      onClose={() => close("importConnections")}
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
      onClose={() => close("connect")}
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
        close("production");
      }}
      onConfirm={() => {
        prodAsk.answer(true);
        close("production");
      }}
    />
  );
  const confirmEl = removing && (
    <ConfirmDialog
      title={`Remove ${removing.name}?`}
      message={`This deletes the saved data source and its password from the ${secretStore()}. The database itself is not touched.`}
      confirmLabel="Remove"
      onConfirm={() => remove(removing)}
      onCancel={() => close("remove")}
    />
  );

  const newTableEl = creating && (
    <Suspense fallback={null}>
      <NewTableDialog
        conn={creating.conn}
        schema={creating.schema}
        onClose={() => close("newTable")}
        onCreated={(table) => {
          const { conn, schema } = creating;
          close("newTable");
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
        onClose={() => close("newView")}
        onCreated={(view) => {
          const { conn, schema } = creatingView;
          close("newView");
          void refresh(conn, () => openTable(conn, schema, view, "data"));
        }}
      />
    </Suspense>
  );
  const newSchemaEl = creatingSchema && (
    <Suspense fallback={null}>
      <NewSchemaDialog
        conn={creatingSchema}
        onClose={() => close("newSchema")}
        onCreated={() => {
          close("newSchema");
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
        onClose={() => close("dropSchema")}
        onDone={() => {
          const { conn, schema } = droppingSchema;
          close("dropSchema");
          void refresh(conn, () => applySchemaDrop(conn.id, schema.name));
        }}
      />
    </Suspense>
  );
  const dropRoutineEl = droppingRoutine && (
    <Suspense fallback={null}>
      <DropRoutineDialog
        {...droppingRoutine}
        onClose={() => close("dropRoutine")}
        onDone={() => {
          const { conn, schema, routineKind, name } = droppingRoutine;
          close("dropRoutine");
          routineDropped(conn.id, schema, routineKind, name);
          void refresh(conn);
        }}
      />
    </Suspense>
  );
  const exportSchemaEl = scripting && (
    <Suspense fallback={null}>
      <ExportSchemaDialog conn={scripting.conn} schema={scripting.schema} onClose={() => close("exportSchema")} />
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
        onClose={() => close("tableAction")}
        onDone={(change) => {
          const { conn, schema, table } = acting;
          close("tableAction");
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
      onClose={() => close("importData")}
      onImported={() => {
        setImportTick((n) => n + 1);
        void refresh(importing.conn);
      }}
    />
    </Suspense>
  );
  const exportEl = exporting && <ExportDialog conn={exporting.conn} source={exporting.source} onClose={() => close("exportData")} />;

  if (conns.length === 0) {
    return (
      <>
        <Welcome
          saved={saved}
          error={notice}
          busy={busy || connecting.size > 0}
          onNewSource={() => show("connect", { editing: null })}
          onOpenFile={openFilePicker}
          onOpenSample={openSample}
          onOpenSaved={openSaved}
          onRemove={(c) => show("remove", c)}
          onEdit={(c) => show("connect", { editing: c })}
          onImportConnections={() => show("importConnections", true)}
          onSettings={() => show("settings", {})}
        />
        {settingsEl}
        {updateEl}
        {searchEl}
        {dialogEl}
        {importConnsEl}
        {aiEl}
        {confirmEl}
{exportEl}
{importEl}
      </>
    );
  }

  return (
    <div className="app">
      <Header conn={activeConn} onRun={activeTab?.kind === "console" && canRun ? () => runRef.current?.() : null} onSettings={() => show("settings", {})} onSearch={() => show("search", true)} />
      {settingsEl}
      {searchEl}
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
          onImport={(conn, schema, table) => show("importData", { conn, schema, table })}
          onNewTable={(conn, schema) => show("newTable", { conn, schema })}
          onNewView={(conn, schema) => show("newView", { conn, schema })}
          onNewSchema={(c) => show("newSchema", c)}
          onDropSchema={(conn, schema) => show("dropSchema", { conn, schema })}
          onExportSchema={(conn, schema) => show("exportSchema", { conn, schema })}
          onTableAction={(conn, schema, table, action) => show("tableAction", { conn, schema, table, action })}
          onExport={(conn, schema, table) => show("exportData", { conn, source: { kind: "table", schema, table, columns: conn.schema.schemas.find((s) => s.name === schema)?.tables.find((t) => t.name === table)?.columns.map((c) => c.name) ?? [] } })}
          onOpenConsole={openConsole}
          onOpenRoutine={openRoutine}
          onDropRoutine={(conn, schema, routineKind, name) => show("dropRoutine", { conn, schema, routineKind, name })}
          onConnect={(c) => void connectConfig(c)}
          onDisconnect={disconnect}
          onRefresh={refresh}
          onSchemaLoaded={(id, placeholder, read) => setConns((cs) => cs.map((c) => (c.id === id ? { ...c, schema: withSchema(c.schema, placeholder, read) } : c)))}
          onEdit={(c) => show("connect", { editing: c })}
          onRemove={(c) => show("remove", c)}
          onAdd={() => show("connect", { editing: null })}
        />
        <main className="main">
          {savedNote && (
            <div className="banner ok notice" role="status">
              <span>{savedNote}</span>
              <button type="button" className="icon-btn small" aria-label="Dismiss" onClick={() => setSavedNote(null)}>
                <Icon d={PATHS.close} size={12} width={2.5} />
              </button>
            </div>
          )}
          {notice && (
            <div className="banner error notice" role="alert">
              <span>{notice}</span>
              <button type="button" className="icon-btn small" aria-label="Dismiss" onClick={() => setNotice(null)}>
                <Icon d={PATHS.close} size={12} width={2.5} />
              </button>
            </div>
          )}
          <TabStrip tabs={tabs} activeKey={activeKey} onSelect={setActiveKey} onClose={closeTabs} colorOf={(t) => ("connId" in t ? sourceColor(conns.find((c) => c.id === t.connId)?.config) : undefined)} />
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
            onUnsaved={setUnsaved}
            onRunning={setRunning}
            saved={saved}
            registerRun={registerRun}
            onRoutineSaved={routineSaved}
            onDropRoutine={(conn, schema, routineKind, name) => show("dropRoutine", { conn, schema, routineKind, name })}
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
        onInstallUpdate={() => show("updateAsk", true)}
        onRestartUpdate={() => void updater.restart(mayRestart)}
        onUpdateProblem={() => show("settings", { at: "updates" })}
        ai={ai}
        onAi={() => show("ai", true)}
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
      {dropRoutineEl}
      {tableActionEl}
      {dropSchemaEl}
      {/* Over other dialogs: its question has a time limit. */}
      {aiEl}
      {/* Over any dialog that led to the question. */}
      {closeEl}
      {/* Last, so it sits over whichever dialog asked to change a production source. */}
      {prodEl}
    </div>
  );
}

