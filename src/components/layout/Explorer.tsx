import { useCallback, useMemo, useState } from "react";
import { ContextMenu, type MenuItem } from "@/components/common/ContextMenu";
import { DriverIcon } from "@/components/common/driverIcons";
import { Icon, PATHS } from "@/components/common/Icon";
import { KINDS, kindOf } from "@/lib/grid/columnKind";
import type { ColumnInfo, ConnectionConfig, SchemaInfo, TableInfo } from "@/lib/api";
import { qualifiedName, quoteIdent, selectDistinct, selectTop } from "@/lib/db/sql";
import { DRIVER_LABEL, connDetail, type ColumnActionName, type Conn, type TableViewMode } from "@/lib/types";
import { TextInput } from "@/components/common/ui";
import { copyText } from "@/lib/app/clipboard";
import { tableActionItems, type TableActionName } from "@/components/layout/tableActionItems";
import { columnActionItems } from "@/components/layout/columnActionItems";

export interface ExplorerActions {
  onOpenTable: (conn: Conn, schema: string, table: string, view?: TableViewMode) => void;
  onOpenCollection: (conn: Conn, database: string, collection: string) => void;
  onOpenRedis: (conn: Conn, database: string, group: string) => void;
  onOpenDiagram: (conn: Conn, schema: string, focus?: string) => void;
  onExport: (conn: Conn, schema: string, table: string) => void;
  onImport: (conn: Conn, schema: string, table: string) => void;
  onNewTable: (conn: Conn, schema: string) => void;
  onNewView: (conn: Conn, schema: string) => void;
  onNewSchema: (conn: Conn) => void;
  onDropSchema: (conn: Conn, schema: SchemaInfo) => void;
  onExportSchema: (conn: Conn, schema: string) => void;
  onTableAction: (conn: Conn, schema: string, table: TableInfo, action: TableActionName) => void;
  onColumnAction: (conn: Conn, schema: string, table: string, column: string, action: ColumnActionName) => void;
  onCompare: (conn: Conn, schema?: string, table?: string) => void;
  onOpenConsole: (conn: Conn, sql: string, run: boolean) => void;
  onConnect: (config: ConnectionConfig) => void;
  onDisconnect: (conn: Conn) => void;
  onRefresh: (conn: Conn) => void;
  onEdit: (config: ConnectionConfig) => void;
  onRemove: (config: ConnectionConfig) => void;
  onAdd: () => void;
}

interface Props extends ExplorerActions {
  saved: ConnectionConfig[];
  conns: Conn[];
  activeTable: { connId: string; schema: string; table: string } | null;
  /** Ids being connected right now. */
  connecting: Set<string>;
}

type Target =
  | { kind: "source"; config: ConnectionConfig; conn: Conn | null }
  | { kind: "schema"; conn: Conn; schema: SchemaInfo }
  | { kind: "folder"; conn: Conn; schema: SchemaInfo; folder: "tables" | "views" }
  | { kind: "table"; conn: Conn; schema: SchemaInfo; table: TableInfo }
  | { kind: "column"; conn: Conn; schema: SchemaInfo; table: TableInfo; column: ColumnInfo };

function Chevron({ open }: { open: boolean }) {
  return (
    <span className={"chev" + (open ? " open" : "")}>
      <Icon d={PATHS.chevron} size={12} color="var(--text-3)" width={2.5} />
    </span>
  );
}

const copy = (text: string) => void copyText(text);

/** Show a schema level for server databases only: a SQLite file has just "main". */
const hasSchemaLevel = (conn: Conn) => conn.config.driver !== "sqlite";

export function Explorer(props: Props) {
  const { saved, conns, activeTable, connecting } = props;
  const [filter, setFilter] = useState("");
  const [menu, setMenu] = useState<{ x: number; y: number; target: Target } | null>(null);
  // What the user has opened or closed; anything absent follows its default.
  const [overrides, setOverrides] = useState<Map<string, boolean>>(new Map());

  const isOpen = (key: string, fallback: boolean) => overrides.get(key) ?? fallback;
  const toggle = (key: string, fallback: boolean) =>
    setOverrides((m) => new Map(m).set(key, !(m.get(key) ?? fallback)));

  const collapse = useCallback((conn: Conn, schema?: string) => {
    setOverrides((m) => {
      const next = new Map(m);
      const prefix = schema === undefined ? conn.id : `${conn.id}/${schema}`;
      for (const s of conn.schema.schemas) {
        if (schema !== undefined && s.name !== schema) continue;
        next.set(`${conn.id}/${s.name}`, false);
        next.set(`${conn.id}/${s.name}/tables`, false);
        next.set(`${conn.id}/${s.name}/views`, false);
        for (const t of s.tables) next.set(`${conn.id}/${s.name}/${t.name}`, false);
      }
      if (schema === undefined) next.set(prefix, true); // stay on the connection itself
      return next;
    });
  }, []);

  const needle = filter.trim().toLowerCase();
  const filtering = needle !== "";

  // Saved sources first, then anything open that is not saved (the sample).
  const rows = useMemo(() => {
    const out = saved.map((config) => ({ config, conn: conns.find((c) => c.id === config.id) ?? null }));
    for (const conn of conns) if (!saved.some((s) => s.id === conn.id)) out.push({ config: conn.config, conn });
    return out;
  }, [saved, conns]);

  /** MongoDB has no SQL, structure or schema tools, so its menus are short. */
  const mongoMenu = (t: Target): MenuItem[] => {
    const refresh = (conn: Conn): MenuItem => ({ label: "Refresh", onSelect: () => props.onRefresh(conn) });
    if (t.kind === "table")
      return [
        t.conn.config.driver === "redis"
          ? { label: "Browse keys", onSelect: () => props.onOpenRedis(t.conn, t.schema.name, t.table.name) }
          : { label: "Open documents", onSelect: () => props.onOpenCollection(t.conn, t.schema.name, t.table.name) },
        { label: "Copy name", onSelect: () => copy(t.table.name) },
      ];
    if (t.kind === "schema") return [refresh(t.conn), { label: "Copy name", onSelect: () => copy(t.schema.name) }, { label: "Collapse all", onSelect: () => collapse(t.conn, t.schema.name) }];
    if (t.kind === "folder") return [refresh(t.conn)];
    if (t.kind === "column") return [];
    const { config, conn } = t;
    return [
      conn ? refresh(conn) : { label: "Connect", onSelect: () => props.onConnect(config) },
      { label: "Edit data source…", onSelect: () => props.onEdit(config) },
      { label: "Copy name", onSelect: () => copy(config.name) },
      { separator: true },
      { label: "Disconnect", disabled: !conn, hint: conn ? undefined : "Not connected", onSelect: () => conn && props.onDisconnect(conn) },
      { label: "Remove data source…", danger: true, onSelect: () => props.onRemove(config) },
    ];
  };

  const menuItems = (t: Target): MenuItem[] => {
    const driver = t.kind === "source" ? t.config.driver : t.conn.config.driver;
    if (driver === "mongodb" || driver === "redis") return mongoMenu(t);
    switch (t.kind) {
      case "source": {
        const { config, conn } = t;
        return [
          conn
            ? { label: "Open query console", onSelect: () => props.onOpenConsole(conn, "", false) }
            : { label: "Connect", onSelect: () => props.onConnect(config) },
          { label: "Refresh", disabled: !conn, hint: conn ? undefined : "Connect first", onSelect: () => conn && props.onRefresh(conn) },
          { separator: true },
          { label: "Edit data source…", disabled: !!conn?.sample, onSelect: () => props.onEdit(config) },
          { label: "Collapse all", disabled: !conn, onSelect: () => conn && collapse(conn) },
          { separator: true },
          // A SQLite file has no schema level, so what belongs to a schema sits here.
          ...(conn && config.driver === "sqlite" ? [newView(conn, "main"), { label: "Export…", onSelect: () => props.onExportSchema(conn, "main") }] : []),
          // MongoDB and Redis have no schemas to make.
          ...(config.driver === "mongodb" || config.driver === "redis" ? [] : [newSchema(config, conn)]),
          { separator: true },
          { label: "Disconnect", disabled: !conn, hint: conn ? undefined : "Not connected", onSelect: () => conn && props.onDisconnect(conn) },
          { label: "Remove data source…", danger: true, disabled: !!conn?.sample, hint: conn?.sample ? "The sample is not saved" : undefined, onSelect: () => props.onRemove(config) },
        ];
      }
      case "schema":
        return [
          { label: "Open query console", onSelect: () => props.onOpenConsole(t.conn, "", false) },
          { label: "Refresh", onSelect: () => props.onRefresh(t.conn) },
          { separator: true },
          { label: "Copy name", onSelect: () => copy(t.schema.name) },
          { label: "Collapse all", onSelect: () => collapse(t.conn, t.schema.name) },
          { separator: true },
          { label: "New table…", onSelect: () => props.onNewTable(t.conn, t.schema.name) },
          newView(t.conn, t.schema.name),
          { label: "Schema diagram", onSelect: () => props.onOpenDiagram(t.conn, t.schema.name) },
          { label: "Export…", onSelect: () => props.onExportSchema(t.conn, t.schema.name) },
          // A SQLite database is its file, so there is nothing to drop there.
          ...(t.conn.config.driver === "sqlite" ? [] : [{ separator: true as const }, dropSchema(t.conn, t.schema)]),
        ];
      case "folder":
        return [
          { label: "Refresh", onSelect: () => props.onRefresh(t.conn) },
          { label: "Collapse all", onSelect: () => collapse(t.conn, t.schema.name) },
          { separator: true },
          t.folder === "tables"
            ? { label: "New table…", onSelect: () => props.onNewTable(t.conn, t.schema.name) }
            : newView(t.conn, t.schema.name),
        ];
      case "table": {
        const d = t.conn.config.driver;
        return [
          { label: "Open data", onSelect: () => props.onOpenTable(t.conn, t.schema.name, t.table.name) },
          { label: "Select top 100 rows", onSelect: () => props.onOpenConsole(t.conn, selectTop(d, t.schema.name, t.table.name), true) },
          { separator: true },
          { label: "Copy name", onSelect: () => copy(t.table.name) },
          { label: "Copy qualified name", onSelect: () => copy(qualifiedName(d, t.schema.name, t.table.name)) },
          { separator: true },
          { label: "Structure", onSelect: () => props.onOpenTable(t.conn, t.schema.name, t.table.name, "structure") },
          { label: "DDL", onSelect: () => props.onOpenTable(t.conn, t.schema.name, t.table.name, "ddl") },
          { label: "Schema diagram", onSelect: () => props.onOpenDiagram(t.conn, t.schema.name, t.table.name) },
          { label: "Export…", onSelect: () => props.onExport(t.conn, t.schema.name, t.table.name) },
          { label: "Import data…", onSelect: () => props.onImport(t.conn, t.schema.name, t.table.name) },
          { label: "Compare…", onSelect: () => props.onCompare(t.conn, t.schema.name, t.table.name) },
          { separator: true },
          ...tableActionItems(t.table.kind === "view", t.conn.config.advanced.read_only, (action) =>
            props.onTableAction(t.conn, t.schema.name, t.table, action),
          ),
        ];
      }
      case "column": {
        const d = t.conn.config.driver;
        const q = `${qualifiedName(d, t.schema.name, t.table.name)}.${quoteIdent(d, t.column.name)}`;
        return [
          { label: "Select distinct values", onSelect: () => props.onOpenConsole(t.conn, selectDistinct(d, t.schema.name, t.table.name, t.column.name), true) },
          { separator: true },
          { label: "Copy name", onSelect: () => copy(t.column.name) },
          { label: "Copy qualified name", onSelect: () => copy(q) },
          ...(t.table.kind === "view" ? [] : [{ separator: true as const }]),
          ...columnActionItems(t.table.kind === "view", t.conn.config.advanced.read_only, (action) => props.onColumnAction(t.conn, t.schema.name, t.table.name, t.column.name, action)),
        ];
      }
    }
  };

  const newView = (conn: Conn, schema: string): MenuItem => ({
    label: "New view…",
    ...(conn.config.advanced.read_only ? { disabled: true, hint: "This data source is read-only" } : {}),
    onSelect: () => props.onNewView(conn, schema),
  });

  const newSchema = (config: ConnectionConfig, conn: Conn | null): MenuItem => {
    const why = !conn
      ? "Connect first"
      : config.driver === "sqlite"
        ? "SQLite has no schemas"
        : config.driver === "mysql" && config.database
          ? "This source names one database, so only that one is shown"
          : config.advanced.read_only
            ? "This data source is read-only"
            : undefined;
    return { label: config.driver === "mysql" ? "New database…" : "New schema…", disabled: !!why, hint: why, onSelect: () => conn && props.onNewSchema(conn) };
  };

  const dropSchema = (conn: Conn, schema: SchemaInfo): MenuItem => {
    const mysql = conn.config.driver === "mysql";
    const why = conn.config.advanced.read_only
      ? "This data source is read-only"
      : mysql && conn.config.database
        ? "This source names this database, so it would stop working"
        : undefined;
    return { label: mysql ? "Drop database…" : "Drop schema…", danger: true, disabled: !!why, hint: why, onSelect: () => props.onDropSchema(conn, schema) };
  };

  const onMenu = (e: React.MouseEvent, target: Target) => {
    e.preventDefault();
    e.stopPropagation();
    setMenu({ x: e.clientX, y: e.clientY, target });
  };

  const renderTables = (conn: Conn, schema: SchemaInfo, level: number) => {
    const redis = conn.config.driver === "redis";
    // Collections and key groups have no fixed columns to open out.
    const mongo = conn.config.driver === "mongodb" || redis;
    const groups = [
      { key: "tables" as const, label: redis ? "key groups" : mongo ? "collections" : "tables", items: schema.tables.filter((t) => t.kind === "table") },
      { key: "views" as const, label: "views", items: schema.tables.filter((t) => t.kind === "view") },
    ];
    return groups.map((g) => {
      const items = g.items.filter((t) => !filtering || t.name.toLowerCase().includes(needle));
      if (items.length === 0 && (g.key === "views" || filtering)) return null;
      const gKey = `${conn.id}/${schema.name}/${g.key}`;
      const gOpen = filtering || isOpen(gKey, true);
      return (
        <div key={g.key} role="none">
          <button
            type="button"
            className="row folder"
            role="treeitem"
            aria-level={level}
            aria-expanded={gOpen}
            onClick={() => toggle(gKey, true)}
            onContextMenu={(e) => onMenu(e, { kind: "folder", conn, schema, folder: g.key })}
          >
            <Chevron open={gOpen} />
            <span>{g.label}</span>
            <span className="count">{items.length}</span>
          </button>
          {gOpen &&
            items.map((t) => {
              const tKey = `${conn.id}/${schema.name}/${t.name}`;
              // Collections have no fixed columns to open out.
              const tOpen = !mongo && isOpen(tKey, false);
              const active = activeTable?.connId === conn.id && activeTable.schema === schema.name && activeTable.table === t.name;
              return (
                <div key={t.name} role="none" className="tree-item">
                  <div
                    className={"row table-row" + (active ? " active" : "")}
                    role="treeitem"
                    aria-level={level + 1}
                    aria-expanded={mongo ? undefined : tOpen}
                    aria-selected={active}
                    onContextMenu={(e) => onMenu(e, { kind: "table", conn, schema, table: t })}
                  >
                    {mongo ? (
                      <span className="twisty" />
                    ) : (
                    <button type="button" className="twisty" aria-label={`${tOpen ? "Hide" : "Show"} columns of ${t.name}`} onClick={() => toggle(tKey, false)}>
                      <Chevron open={tOpen} />
                    </button>
                    )}
                    <button type="button" className="row-main" onClick={() => (redis ? props.onOpenRedis : mongo ? props.onOpenCollection : props.onOpenTable)(conn, schema.name, t.name)}>
                      <Icon d={t.kind === "view" ? PATHS.view : redis ? PATHS.folder : PATHS.table} size={14} color={redis ? "var(--k-e0af68)" : "var(--text-3)"} />
                      <span className="ellipsis">{t.name}</span>
                      {t.documents !== undefined && <span className="count">{t.documents.toLocaleString()}</span>}
                    </button>
                  </div>
                  {tOpen && (
                    <div className="cols" role="group">
                      {t.columns.map((c) => {
                        const kind = KINDS[kindOf(c.name, c.data_type)];
                        return (
                          <div
                            key={c.name}
                            className="col-row"
                            role="treeitem"
                            aria-level={level + 2}
                            tabIndex={-1}
                            style={{ color: c.primary_key ? "var(--k-e0af68)" : c.foreign_key ? "var(--k-7aa2f7)" : "var(--text-2)" }}
                            title={`${c.name} · ${c.data_type || "any type"} · ${kind.label}`}
                            onContextMenu={(e) => onMenu(e, { kind: "column", conn, schema, table: t, column: c })}
                          >
                            <span className="col-name">
                              <Icon d={kind.path} size={13} color={kind.color} width={1.8} />
                              <span className="ellipsis">{c.name}</span>
                              {c.primary_key && <span className="pk" title="Primary key">PK</span>}
                              {c.foreign_key && <span className="fk" title="Foreign key">FK</span>}
                            </span>
                            <span className="col-type">{c.data_type.toLowerCase()}</span>
                          </div>
                        );
                      })}
                    </div>
                  )}
                </div>
              );
            })}
        </div>
      );
    });
  };

  /** Arrows move through the rows shown; Right and Left open, close, or step to a child or parent. */
  const treeKeys = (e: React.KeyboardEvent<HTMLDivElement>) => {
    const items = [...e.currentTarget.querySelectorAll<HTMLElement>('[role="treeitem"]')];
    const at = items.findIndex((i) => i.contains(e.target as Node));
    if (at < 0) return;
    const item = items[at];
    const level = (i: HTMLElement) => Number(i.getAttribute("aria-level"));
    const main = (i: HTMLElement) => i.querySelector<HTMLElement>(".row-main") ?? i;
    const open = item.getAttribute("aria-expanded");
    const flip = () => (item.querySelector<HTMLElement>(".twisty[aria-label]") ?? main(item)).click();
    let to: HTMLElement | undefined;
    switch (e.key) {
      case "ArrowDown": to = items[at + 1]; break;
      case "ArrowUp": to = items[at - 1]; break;
      case "Home": to = items[0]; break;
      case "End": to = items[items.length - 1]; break;
      case "ArrowRight":
        if (open === "false") flip();
        else if (items[at + 1] && level(items[at + 1]) > level(item)) to = items[at + 1];
        break;
      case "ArrowLeft":
        if (open === "true") flip();
        else to = items.slice(0, at).reverse().find((i) => level(i) < level(item));
        break;
      default:
        return;
    }
    e.preventDefault();
    if (to) main(to).focus();
  };

  const anyMatch = conns.some((c) => c.schema.schemas.some((s) => s.tables.some((t) => t.name.toLowerCase().includes(needle))));

  return (
    <nav className="explorer" aria-label="Database explorer">
      <div className="explorer-head">
        <span className="section-label">Database Explorer</span>
        <button type="button" className="icon-btn small" aria-label="Add data source" onClick={props.onAdd}>
          <Icon d={PATHS.plus} size={16} />
        </button>
      </div>
      <TextInput type="text" className="filter" aria-label="Filter objects" placeholder="Filter" value={filter} onChange={(e) => setFilter(e.target.value)} />
      <div className="tree" role="tree" onKeyDown={treeKeys}>
        {rows.map(({ config, conn }) => {
          const busy = connecting.has(config.id);
          const connOpen = !!conn && (filtering || isOpen(conn.id, true));
          return (
            <div key={config.id} role="none">
              <div
                className="row conn-row"
                role="treeitem"
                aria-level={1}
                aria-expanded={conn ? connOpen : undefined}
                onContextMenu={(e) => onMenu(e, { kind: "source", config, conn })}
              >
                <button
                  type="button"
                  className="row-main"
                  disabled={busy}
                  title={conn ? `${DRIVER_LABEL[config.driver]} ${conn.version} · ${connDetail(config, conn.sample)}` : `Connect to ${config.name}`}
                  onClick={() => (conn ? toggle(conn.id, true) : props.onConnect(config))}
                >
                  {conn ? <Chevron open={connOpen} /> : <span className="chev-space" />}
                  <span className={"conn-icon" + (conn ? "" : " off")}>
                    <DriverIcon driver={config.driver} size={18} />
                  </span>
                  <span className={"conn-name" + (conn ? "" : " off")}>{config.name}</span>
                  <span className="count">{busy ? "connecting…" : conn ? conn.version : "not connected"}</span>
                </button>
                {conn && (
                  <button type="button" className="row-action" aria-label={`Disconnect ${config.name}`} title="Disconnect" onClick={() => props.onDisconnect(conn)}>
                    <Icon d={PATHS.disconnect} size={14} />
                  </button>
                )}
              </div>
              {conn &&
                connOpen &&
                (hasSchemaLevel(conn)
                  ? conn.schema.schemas
                      .filter((s) => !filtering || s.tables.some((t) => t.name.toLowerCase().includes(needle)))
                      .map((s) => {
                        const sKey = `${conn.id}/${s.name}`;
                        const def = conn.schema.schemas.length === 1 || s.name === conn.schema.database || s.name === "public";
                        const sOpen = filtering || isOpen(sKey, def);
                        return (
                          <div key={s.name} role="none" className="schema-group">
                            <button
                              type="button"
                              className="row folder schema-row"
                              role="treeitem"
                              aria-level={2}
                              aria-expanded={sOpen}
                              onClick={() => toggle(sKey, def)}
                              onContextMenu={(e) => onMenu(e, { kind: "schema", conn, schema: s })}
                            >
                              <Chevron open={sOpen} />
                              <Icon d={PATHS.layers} size={13} color="var(--text-3)" />
                              <span className="ellipsis">{s.name}</span>
                              <span className="count">{s.tables.length}</span>
                            </button>
                            {sOpen && <div className="nested">{renderTables(conn, s, 3)}</div>}
                          </div>
                        );
                      })
                  : conn.schema.schemas.map((s) => <div key={s.name} role="none">{renderTables(conn, s, 2)}</div>))}
            </div>
          );
        })}
        {rows.length === 0 && <p className="tree-empty">No data sources yet. Use + to add one.</p>}
        {filtering && conns.length > 0 && !anyMatch && <p className="tree-empty">Nothing matches “{filter}”.</p>}
      </div>
      {menu && <ContextMenu x={menu.x} y={menu.y} items={menuItems(menu.target)} onClose={() => setMenu(null)} />}
    </nav>
  );
}
