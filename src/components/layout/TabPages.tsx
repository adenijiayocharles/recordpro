import { lazy, Suspense, type ReactNode } from "react";
import { ErrorBoundary } from "@/components/common/ErrorBoundary";
import { HistoryView } from "@/components/console/HistoryView";
import { TableView } from "@/components/table/TableView";
import type { ConnectionConfig, HistoryEntry, RoutineKind } from "@/lib/api";
import type { Conn, Status, Tab, TableViewMode } from "@/lib/types";

// Screens that are not needed to start working load when they are first opened.
const ConsoleView = lazy(() => import("@/components/console/ConsoleView").then((m) => ({ default: m.ConsoleView })));
const CompareView = lazy(() => import("@/components/schema/CompareView").then((m) => ({ default: m.CompareView })));
const RedisView = lazy(() => import("@/components/redis/RedisView").then((m) => ({ default: m.RedisView })));
const CollectionView = lazy(() => import("@/components/mongo/CollectionView").then((m) => ({ default: m.CollectionView })));
const DiagramView = lazy(() => import("@/components/schema/DiagramView").then((m) => ({ default: m.DiagramView })));

const RoutineView = lazy(() => import("@/components/routines/RoutineView").then((m) => ({ default: m.RoutineView })));

const noop = () => undefined;

/** One tab's page. Every tab stays mounted (hidden) so it keeps its state; if one fails to draw, only it shows the message. */
function Pane({ hidden, title, children }: { hidden: boolean; title: string; children: ReactNode }) {
  return (
    <div className="tab-pane" hidden={hidden}>
      <ErrorBoundary what={`the ${title} tab`}>
        <Suspense fallback={null}>{children}</Suspense>
      </ErrorBoundary>
    </div>
  );
}

interface Props {
  tabs: Tab[];
  activeKey: string | null;
  conns: Conn[];
  /** Only the SQL sources, for the tools that skip MongoDB and Redis. */
  sqlConns: Conn[];
  /** Bumped after an import so open table tabs reload. */
  importTick: number;
  onStatus: (s: Status) => void;
  onTableView: (key: string, view: TableViewMode) => void;
  onColumnRequestDone: (key: string) => void;
  onOpenTable: (conn: Conn, schema: string, table: string, view: TableViewMode, filter?: string) => void;
  onOpenConsole: (conn: Conn, sql: string, run: boolean) => void;
  onOpenHistory: () => void;
  onOpenFromHistory: (entry: HistoryEntry, run: boolean) => void;
  onRefresh: (conn: Conn) => void;
  /** A console reports whether it has an open transaction. */
  onTxn: (key: string, open: boolean) => void;
  /** A table tab reports whether it has unapplied work. */
  onUnsaved: (key: string, dirty: boolean) => void;
  onRunning: (key: string, stop: (() => Promise<unknown>) | null) => void;
  /** Saved data sources, for history entries. */
  saved: ConnectionConfig[];
  registerRun: (fn: (() => void) | null) => void;
  onRoutineSaved: (key: string, kind: RoutineKind, name: string) => void;
  onDropRoutine: (conn: Conn, schema: string, kind: RoutineKind, name: string) => void;
}

/** Every open tab's page, shown or hidden. */
export function TabPages({ tabs, activeKey, conns, sqlConns, importTick, onStatus, onTableView, onColumnRequestDone, onOpenTable, onOpenConsole, onOpenHistory, onOpenFromHistory, onRefresh, onTxn, onUnsaved, onRunning, saved, registerRun, onRoutineSaved, onDropRoutine }: Props) {
  return (
    <>
      {tabs.map((t) => {
        const active = t.key === activeKey;
        const pane = (children: ReactNode) => (
          <Pane key={t.kind === "table" ? `${t.key}:${t.epoch ?? 0}` : t.key} hidden={!active} title={t.title}>
            {children}
          </Pane>
        );
        if (t.kind === "history") return pane(<HistoryView conns={conns} saved={saved} active={active} onOpen={onOpenFromHistory} />);
        if (t.kind === "compare") {
          return pane(<CompareView conns={sqlConns} initial={t.left} active={active} onStatus={onStatus} onOpenInEditor={(conn, sql) => onOpenConsole(conn, sql, false)} />);
        }
        const conn = conns.find((c) => c.id === t.connId);
        if (!conn) return null;
        switch (t.kind) {
          case "redis":
            return pane(<RedisView conn={conn} db={t.db} pattern={t.pattern} active={active} onStatus={onStatus} />);
          case "collection":
            return pane(<CollectionView conn={conn} database={t.database} collection={t.collection} active={active} onStatus={onStatus} />);
          case "console":
            return pane(
              <ConsoleView
                conn={conn}
                initialSql={t.initialSql}
                autoRun={!!t.autoRun}
                active={active}
                onSql={noop}
                onStatus={onStatus}
                onOpenHistory={onOpenHistory}
                session={t.key}
                onTxn={(open) => onTxn(t.key, open)}
                onOpenInEditor={(sql) => onOpenConsole(conn, sql, false)}
                registerRun={registerRun}
              />,
            );
          case "routine":
            return pane(
              <RoutineView
                conn={conn}
                schema={t.schema}
                routineKind={t.routineKind}
                name={t.name}
                active={active}
                run={t.run}
                onRunning={(stop) => onRunning(t.key, stop)}
                onUnsaved={(dirty) => onUnsaved(t.key, dirty)}
                onSaved={(kind, name) => onRoutineSaved(t.key, kind, name)}
                onDrop={(kind, name) => onDropRoutine(conn, t.schema, kind, name)}
                onRefresh={() => onRefresh(conn)}
              />,
            );
          case "diagram":
            return pane(<DiagramView conn={conn} schema={t.schema} focus={t.focus} active={active} onStatus={onStatus} onBackToEditor={() => onOpenConsole(conn, "", false)} />);
          case "table": {
            const table = conn.schema.schemas.find((s) => s.name === t.schema)?.tables.find((x) => x.name === t.table);
            return pane(
              table ? (
                <TableView
                  conn={conn}
                  schema={t.schema}
                  table={table}
                  active={active}
                  onStatus={onStatus}
                  view={t.view}
                  onView={(v) => onTableView(t.key, v)}
                  onOpenInEditor={(sql) => onOpenConsole(conn, sql, false)}
                  onSchemaChanged={() => onRefresh(conn)}
                  externalReload={importTick}
                  openFilter={t.filter}
                  columnRequest={t.columnRequest}
                  onColumnRequestDone={() => onColumnRequestDone(t.key)}
                  onUnsaved={(dirty) => onUnsaved(t.key, dirty)}
                  onOpenReference={(schema, tbl, filter) => onOpenTable(conn, schema, tbl, "data", filter)}
                />
              ) : (
                <div className="main-empty">
                  <strong>{t.table} is gone</strong>
                  <span>It no longer exists in {conn.config.name}. Refresh the explorer or close this tab.</span>
                </div>
              ),
            );
          }
        }
      })}
    </>
  );
}
