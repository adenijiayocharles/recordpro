import { useCallback, useState } from "react";
import { open } from "@tauri-apps/plugin-dialog";
import { ConnectDialog } from "./components/ConnectDialog";
import { Explorer } from "./components/Explorer";
import { Header } from "./components/Header";
import { Icon, PATHS } from "./components/Icon";
import { StatusBar } from "./components/StatusBar";
import { TableView } from "./components/TableView";
import { ToolRail } from "./components/ToolRail";
import { Welcome } from "./components/Welcome";
import { api, errorMessage, type Opened } from "./lib/api";
import { useRecents, type Recent } from "./lib/recents";
import type { Conn, Status, Tab } from "./lib/types";

const basename = (path: string) => path.split(/[\\/]/).pop() ?? path;
const stem = (file: string) => file.replace(/\.[^.]+$/, "");

export default function App() {
  const [conns, setConns] = useState<Conn[]>([]);
  const [tabs, setTabs] = useState<Tab[]>([]);
  const [activeKey, setActiveKey] = useState<string | null>(null);
  const [dialogOpen, setDialogOpen] = useState(false);
  const [status, setStatus] = useState<Status>({});
  const [welcomeError, setWelcomeError] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);
  const { recents, remember, forget } = useRecents();

  const activeTab = tabs.find((t) => t.key === activeKey) ?? null;
  const activeConn = conns.find((c) => c.id === activeTab?.connId) ?? conns[conns.length - 1] ?? null;
  const activeTable = activeTab
    ? conns.find((c) => c.id === activeTab.connId)?.schema.tables.find((t) => t.name === activeTab.table) ?? null
    : null;

  const addConn = (opened: Opened, name: string, detail: string) => {
    setConns((cs) => [...cs, { id: opened.id, name, detail, version: opened.schema.version, schema: opened.schema }]);
  };

  const connectFile = async (name: string, path: string) => {
    const opened = await api.connectSqlite(path);
    addConn(opened, name, basename(path));
    remember({ name, path });
    setDialogOpen(false);
  };

  /** Run a Welcome-screen action, showing any failure in the banner. */
  const guarded = async (action: () => Promise<void>) => {
    setBusy(true);
    setWelcomeError(null);
    try {
      await action();
    } catch (e) {
      setWelcomeError(errorMessage(e));
    } finally {
      setBusy(false);
    }
  };

  const openSample = () =>
    guarded(async () => {
      addConn(await api.openSample(), "sample", "in memory");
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
      if (typeof picked === "string") await connectFile(stem(basename(picked)), picked);
    });

  const openRecent = (r: Recent) => guarded(() => connectFile(r.name, r.path));

  const openTable = useCallback((connId: string, table: string) => {
    const key = `${connId}/${table}`;
    setTabs((ts) => (ts.some((t) => t.key === key) ? ts : [...ts, { key, connId, table }]));
    setActiveKey(key);
  }, []);

  const closeTab = (key: string) => {
    const index = tabs.findIndex((t) => t.key === key);
    const rest = tabs.filter((t) => t.key !== key);
    setTabs(rest);
    if (activeKey === key) {
      setActiveKey(rest.length ? rest[Math.min(index, rest.length - 1)].key : null);
      setStatus({});
    }
  };

  const disconnect = async (id: string) => {
    await api.disconnect(id).catch(() => undefined);
    const rest = tabs.filter((t) => t.connId !== id);
    setConns((cs) => cs.filter((c) => c.id !== id));
    setTabs(rest);
    if (activeTab?.connId === id) {
      setActiveKey(rest.length ? rest[rest.length - 1].key : null);
      setStatus({});
    }
  };

  const dialog = dialogOpen && <ConnectDialog onClose={() => setDialogOpen(false)} onConnect={connectFile} />;

  if (conns.length === 0) {
    return (
      <>
        <Welcome
          recents={recents}
          error={welcomeError}
          busy={busy}
          onNewSource={() => setDialogOpen(true)}
          onOpenFile={openFilePicker}
          onOpenSample={openSample}
          onOpenRecent={openRecent}
          onForget={forget}
        />
        {dialog}
      </>
    );
  }

  return (
    <div className="app">
      <Header conn={activeConn} />
      <div className="workspace">
        <ToolRail />
        <Explorer
          conns={conns}
          activeTable={activeTab}
          onOpenTable={openTable}
          onAdd={() => setDialogOpen(true)}
          onDisconnect={disconnect}
        />
        <main className="main">
          {tabs.length > 0 && (
            <div className="tabstrip" role="tablist" aria-label="Open tables">
              {tabs.map((t) => {
                const active = t.key === activeKey;
                return (
                  <div key={t.key} className={"doc-tab" + (active ? " active" : "")}>
                    <button
                      type="button"
                      role="tab"
                      aria-selected={active}
                      className="doc-tab-main"
                      onClick={() => setActiveKey(t.key)}
                    >
                      <Icon d={PATHS.table} size={13} color="var(--text-3)" />
                      {t.table}
                    </button>
                    <button type="button" className="doc-tab-close" aria-label={`Close ${t.table}`} onClick={() => closeTab(t.key)}>
                      <Icon d={PATHS.close} size={12} width={2.5} />
                    </button>
                  </div>
                );
              })}
            </div>
          )}
          {activeTab && activeTable && activeConn ? (
            <TableView
              key={activeTab.key}
              conn={conns.find((c) => c.id === activeTab.connId)!}
              table={activeTable}
              onStatus={setStatus}
            />
          ) : (
            <div className="main-empty">
              <Icon d={PATHS.table} size={32} width={1.5} />
              <strong>Open a table</strong>
              <span>Pick a table in the Database Explorer to see its rows.</span>
            </div>
          )}
        </main>
      </div>
      <StatusBar conn={activeConn} status={status} />
      {dialog}
    </div>
  );
}
