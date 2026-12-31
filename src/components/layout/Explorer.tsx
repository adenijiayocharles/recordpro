import { sourceColor, tint } from "@/lib/app/sourceColor";
import { useCallback, useEffect, useLayoutEffect, useMemo, useRef, useState } from "react";
import { defaultRangeExtractor, useVirtualizer } from "@tanstack/react-virtual";
import { ContextMenu, type MenuItem } from "@/components/common/ContextMenu";
import { DriverIcon } from "@/components/common/driverIcons";
import { Icon, PATHS } from "@/components/common/Icon";
import { KINDS, kindOf } from "@/lib/grid/columnKind";
import { api, type ColumnInfo, type ConnectionConfig, type SchemaInfo, type ServerGroup, type TableInfo, type RoutineInfo, type RoutineKind } from "@/lib/api";
import { qualifiedName, quoteIdent, selectDistinct, selectTop } from "@/lib/db/sql";
import { DRIVER_LABEL, connDetail, type ColumnActionName, type Conn, type TableViewMode } from "@/lib/types";
import { TextInput } from "@/components/common/ui";
import { useSettings } from "@/lib/app/settings";
import { siblingPlaces } from "@/lib/app/tree";
import { SYSTEM_SCHEMA_HINT, isSystemSchema, originOf } from "@/lib/db/systemSchemas";
import { useOnDemand } from "@/lib/hooks/useOnDemand";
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
  /** A system database has been read; `placeholder` is the empty entry it replaces. */
  onSchemaLoaded: (connId: string, placeholder: SchemaInfo, read: SchemaInfo) => void;
  onEdit: (config: ConnectionConfig) => void;
  onRemove: (config: ConnectionConfig) => void;
  onAdd: () => void;
  /** `name` is null for a new one. */
  onOpenRoutine: (conn: Conn, schema: string, kind: RoutineKind, name: string | null, run?: boolean) => void;
  onDropRoutine: (conn: Conn, schema: string, kind: RoutineKind, name: string) => void;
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
  | { kind: "column"; conn: Conn; schema: SchemaInfo; table: TableInfo; column: ColumnInfo }
  | { kind: "routineFolder"; conn: Conn; schema: SchemaInfo; routineKind: RoutineKind }
  | { kind: "routine"; conn: Conn; schema: SchemaInfo; routineKind: RoutineKind; name: string }
  | { kind: "serverFolder"; conn: Conn }
  | { kind: "serverObject"; conn: Conn; name: string };

/** The two folders a MySQL database has for its code. */
const ROUTINE_FOLDERS = [
  { kind: "function", label: "functions" },
  { kind: "procedure", label: "procedures" },
] as const;

/** Matches `--tree-row` for each density, and `.col-row` in styles.css. */
const ROW_HEIGHTS = { compact: 24, comfortable: 28, roomy: 34 } as const;
const COLUMN_HEIGHT = 24;

interface Item {
  key: string;
  level: number;
  height: number;
  /** Undefined for a row that does not open. */
  open?: boolean;
  /** Under a schema, so indented once more. */
  nested?: boolean;
  render: (aria: { role: "treeitem"; "aria-level": number; "aria-expanded"?: boolean; "aria-posinset": number; "aria-setsize": number }) => React.ReactNode;
}

function Chevron({ open }: { open: boolean }) {
  return (
    <span className={"chev" + (open ? " open" : "")}>
      <Icon d={PATHS.chevron} size={12} color="var(--text-3)" width={2.5} />
    </span>
  );
}

const copy = (text: string) => void copyText(text);

/** Why nothing may be made or changed in this schema, when it is the server's own. */
const systemHint = (conn: Conn, schema: string) => (isSystemSchema(conn.config.driver, schema) ? SYSTEM_SCHEMA_HINT : undefined);
const offWhen = (why: string | undefined) => (why ? { disabled: true, hint: why } : {});

/** SQLite has no server, and MongoDB and Redis have their own views. */
const hasServerObjects = (conn: Conn) => conn.config.driver === "postgres" || conn.config.driver === "mysql";
const serverKey = (conn: Conn) => `${conn.id}:server`;

/** Show a schema level for server databases only: a SQLite file has just "main". */
/** Alphabetical whatever the case, "shop2" before "shop10", and the server's own databases last. */
const inNameOrder = (conn: Conn) =>
  [...conn.schema.schemas].sort(
    (a, b) =>
      Number(isSystemSchema(conn.config.driver, a.name)) - Number(isSystemSchema(conn.config.driver, b.name)) ||
      a.name.localeCompare(b.name, undefined, { numeric: true, sensitivity: "base" }),
  );
const hasSchemaLevel = (conn: Conn) => conn.config.driver !== "sqlite";

export function Explorer(props: Props) {
  const { saved, conns, activeTable, connecting } = props;
  const [filter, setFilter] = useState("");
  const [menu, setMenu] = useState<{ x: number; y: number; target: Target } | null>(null);
  // What the user has opened or closed; anything absent follows its default.
  const [overrides, setOverrides] = useState<Map<string, boolean>>(new Map());
  const [focusKey, setFocusKey] = useState<string | null>(null);
  const moveTo = useRef<string | null>(null);
  const treeRef = useRef<HTMLDivElement>(null);
  const { density, openTableOn } = useSettings();
  const rowHeight = ROW_HEIGHTS[density];

  const isOpen = (key: string, fallback: boolean) => overrides.get(key) ?? fallback;
  const toggle = (key: string, fallback: boolean) =>
    setOverrides((m) => new Map(m).set(key, !(m.get(key) ?? fallback)));

  const server = useOnDemand<ServerGroup[]>();
  const system = useOnDemand<true>();
  const code = useOnDemand<RoutineInfo[]>();
  const routinesOf = (conn: Conn, schema: string) => code.get(`${conn.id}/${schema}`, originOf(conn.schema));
  const serverState = (conn: Conn) => server.get(conn.id, originOf(conn.schema));
  /** MySQL's own databases are only named at connect; this reads one. */
  const readSystem = (conn: Conn, s: SchemaInfo) => {
    if (s.tables.length > 0 || !isSystemSchema(conn.config.driver, s.name)) return;
    system.ensure(`${conn.id}/${s.name}`, originOf(conn.schema), async () => {
      props.onSchemaLoaded(conn.id, s, await api.systemSchema(conn.id, s.name));
      return true;
    });
  };
  // Routines are read as soon as a source is shown, without holding up its tables. The
  // rest, and the server's own databases, are asked for only when opened.
  useEffect(() => {
    for (const conn of conns) {
      if (hasServerObjects(conn) && (overrides.get(serverKey(conn)) ?? false)) server.ensure(conn.id, originOf(conn.schema), () => api.serverObjects(conn.id));
      for (const s of conn.schema.schemas) {
        if (overrides.get(`${conn.id}/${s.name}`)) readSystem(conn, s);
        if (conn.config.driver === "mysql" && (!isSystemSchema(conn.config.driver, s.name) || (overrides.get(`${conn.id}/${s.name}`) ?? s.name === conn.schema.database)))
          code.ensure(`${conn.id}/${s.name}`, originOf(conn.schema), () => api.listRoutines(conn.id, s.name));
      }
    }
  });

  const collapse = useCallback((conn: Conn, schema?: string) => {
    setOverrides((m) => {
      const next = new Map(m);
      const prefix = schema === undefined ? conn.id : `${conn.id}/${schema}`;
      for (const s of conn.schema.schemas) {
        if (schema !== undefined && s.name !== schema) continue;
        next.set(`${conn.id}/${s.name}`, false);
        next.set(`${conn.id}/${s.name}/tables`, false);
        next.set(`${conn.id}/${s.name}/views`, false);
        for (const f of ROUTINE_FOLDERS) next.set(`${conn.id}/${s.name}/${f.label}`, false);
        for (const t of s.tables) next.set(`${conn.id}/${s.name}/${t.name}`, false);
      }
      if (schema === undefined) {
        next.set(serverKey(conn), false);
        next.set(prefix, true); // stay on the connection itself
      }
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
    if (t.kind !== "source") return [];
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
      case "routineFolder":
        return [
          { label: "Refresh", onSelect: () => props.onRefresh(t.conn) },
          { separator: true },
          { label: `New ${t.routineKind}…`, ...offWhen(routinesLocked(t.conn, t.schema.name)), onSelect: () => props.onOpenRoutine(t.conn, t.schema.name, t.routineKind, null) },
        ];
      case "routine": {
        const why = routinesLocked(t.conn, t.schema.name);
        return [
          { label: "Open", onSelect: () => props.onOpenRoutine(t.conn, t.schema.name, t.routineKind, t.name) },
          { label: "Run…", ...offWhen(why), onSelect: () => props.onOpenRoutine(t.conn, t.schema.name, t.routineKind, t.name, true) },
          { separator: true },
          { label: "Copy name", onSelect: () => copy(t.name) },
          { separator: true },
          { label: "Drop…", danger: true, ...offWhen(why), onSelect: () => props.onDropRoutine(t.conn, t.schema.name, t.routineKind, t.name) },
        ];
      }
      case "serverFolder":
        return [{ label: "Refresh", onSelect: () => props.onRefresh(t.conn) }];
      case "serverObject":
        return [{ label: "Copy name", onSelect: () => copy(t.name) }];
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
          { label: "New table…", ...offWhen(systemHint(t.conn, t.schema.name)), onSelect: () => props.onNewTable(t.conn, t.schema.name) },
          newView(t.conn, t.schema.name),
          { label: "Schema diagram", onSelect: () => props.onOpenDiagram(t.conn, t.schema.name) },
          { label: "Export…", ...offWhen(systemHint(t.conn, t.schema.name)), onSelect: () => props.onExportSchema(t.conn, t.schema.name) },
          // A SQLite database is its file, so there is nothing to drop there.
          ...(t.conn.config.driver === "sqlite" ? [] : [{ separator: true as const }, dropSchema(t.conn, t.schema)]),
        ];
      case "folder":
        return [
          { label: "Refresh", onSelect: () => props.onRefresh(t.conn) },
          { label: "Collapse all", onSelect: () => collapse(t.conn, t.schema.name) },
          { separator: true },
          t.folder === "tables"
            ? { label: "New table…", ...offWhen(systemHint(t.conn, t.schema.name)), onSelect: () => props.onNewTable(t.conn, t.schema.name) }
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
          { label: "Import data…", ...offWhen(systemHint(t.conn, t.schema.name)), onSelect: () => props.onImport(t.conn, t.schema.name, t.table.name) },
          { label: "Compare…", onSelect: () => props.onCompare(t.conn, t.schema.name, t.table.name) },
          { separator: true },
          ...tableActionItems(
            t.table.kind === "view",
            t.conn.config.advanced.read_only,
            (action) => props.onTableAction(t.conn, t.schema.name, t.table, action),
            systemHint(t.conn, t.schema.name),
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
          ...columnActionItems(t.table.kind === "view", t.conn.config.advanced.read_only, (action) => props.onColumnAction(t.conn, t.schema.name, t.table.name, t.column.name, action), systemHint(t.conn, t.schema.name)),
        ];
      }
    }
  };

  /** Why routines here can only be read. */
  const routinesLocked = (conn: Conn, schema: string) => systemHint(conn, schema) ?? (conn.config.advanced.read_only ? "This data source is read-only" : undefined);

  const newView = (conn: Conn, schema: string): MenuItem => ({
    label: "New view…",
    ...offWhen(systemHint(conn, schema) ?? (conn.config.advanced.read_only ? "This data source is read-only" : undefined)),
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
    const why = systemHint(conn, schema.name) ?? (conn.config.advanced.read_only
      ? "This data source is read-only"
      : mysql && conn.config.database
        ? "This source names this database, so it would stop working"
        : undefined);
    return { label: mysql ? "Drop database…" : "Drop schema…", danger: true, disabled: !!why, hint: why, onSelect: () => props.onDropSchema(conn, schema) };
  };

  const onMenu = (e: React.MouseEvent, target: Target) => {
    e.preventDefault();
    e.stopPropagation();
    // The diagram and the like need the tables, opened or not.
    if (target.kind === "schema") readSystem(target.conn, target.schema);
    setMenu({ x: e.clientX, y: e.clientY, target });
  };

  /** The tree as one flat list, so that only the rows near the screen need drawing. */
  const items: Item[] = [];

  const pushTables = (conn: Conn, schema: SchemaInfo, level: number, nested: boolean) => {
    const redis = conn.config.driver === "redis";
    // Collections and key groups have no fixed columns to open out.
    const mongo = conn.config.driver === "mongodb" || redis;
    const groups = [
      { key: "tables" as const, label: redis ? "key groups" : mongo ? "collections" : "tables", items: schema.tables.filter((t) => t.kind === "table") },
      { key: "views" as const, label: "views", items: schema.tables.filter((t) => t.kind === "view") },
    ];
    for (const g of groups) {
      const tables = g.items.filter((t) => !filtering || t.name.toLowerCase().includes(needle));
      if (tables.length === 0 && (g.key === "views" || filtering)) continue;
      const gKey = `${conn.id}/${schema.name}/${g.key}`;
      const gOpen = filtering || isOpen(gKey, true);
      items.push({
        key: `folder:${gKey}`,
        level,
        height: rowHeight,
        open: gOpen,
        nested,
        render: (aria) => (
          <button {...aria} type="button" className="row folder" onClick={() => toggle(gKey, true)} onContextMenu={(e) => onMenu(e, { kind: "folder", conn, schema, folder: g.key })}>
            <Chevron open={gOpen} />
            <span>{g.label}</span>
            <span className="count">{tables.length}</span>
          </button>
        ),
      });
      if (!gOpen) continue;
      for (const t of tables) {
        const tKey = `${conn.id}/${schema.name}/${t.name}`;
        // Collections have no fixed columns to open out.
        const tOpen = !mongo && isOpen(tKey, false);
        const active = activeTable?.connId === conn.id && activeTable.schema === schema.name && activeTable.table === t.name;
        const open = () => (redis ? props.onOpenRedis : mongo ? props.onOpenCollection : props.onOpenTable)(conn, schema.name, t.name);
        items.push({
          key: `table:${tKey}`,
          level: level + 1,
          height: rowHeight,
          open: mongo ? undefined : tOpen,
          nested,
          render: (aria) => (
            <div {...aria} className={"row table-row" + (active ? " active" : "")} aria-selected={active} onContextMenu={(e) => onMenu(e, { kind: "table", conn, schema, table: t })}>
              {mongo ? (
                <span className="twisty" />
              ) : (
                <button type="button" className="twisty" aria-label={`${tOpen ? "Hide" : "Show"} columns of ${t.name}`} onClick={() => toggle(tKey, false)}>
                  <Chevron open={tOpen} />
                </button>
              )}
              <button
                type="button"
                className="row-main"
                onClick={(e) => {
                  // A key press is a click that counts no mouse presses, and always opens.
                  if (openTableOn === "single" || e.detail === 0) open();
                  // The Mac's web view does not focus a clicked button, so nothing would look selected.
                  else e.currentTarget.focus();
                }}
                onDoubleClick={openTableOn === "double" ? open : undefined}
              >
                <Icon d={t.kind === "view" ? PATHS.view : redis ? PATHS.folder : PATHS.table} size={14} color={redis ? "var(--k-e0af68)" : "var(--text-3)"} />
                <span className="ellipsis">{t.name}</span>
                {t.documents !== undefined && <span className="count">{t.documents.toLocaleString()}</span>}
              </button>
            </div>
          ),
        });
        if (!tOpen) continue;
        for (const c of t.columns) {
          const kind = KINDS[kindOf(c.name, c.data_type)];
          items.push({
            key: `column:${tKey}/${c.name}`,
            level: level + 2,
            height: COLUMN_HEIGHT,
            nested,
            render: (aria) => (
              <div className="cols">
                <div
                  {...aria}
                  className="col-row"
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
              </div>
            ),
          });
        }
      }
    }
  };

  /** A line saying something about a folder, such as that it is loading. */
  const pushNote = (key: string, level: number, text: string) =>
    items.push({
      key,
      level,
      height: rowHeight,
      nested: true,
      render: (aria) => (
        <div {...aria} tabIndex={-1} className="row object-row note" title={text}>
          <span className="ellipsis">{text}</span>
        </div>
      ),
    });

  const routineMatches = (conn: Conn, schema: string) => !!routinesOf(conn, schema)?.data?.some((r) => r.name.toLowerCase().includes(needle));

  const pushRoutines = (conn: Conn, schema: SchemaInfo, level: number) => {
    if (conn.config.driver !== "mysql") return;
    const state = routinesOf(conn, schema.name);
    for (const f of ROUTINE_FOLDERS) {
      const list = state?.data?.filter((r) => r.kind === f.kind && (!filtering || r.name.toLowerCase().includes(needle)));
      if (filtering && !list?.length) continue;
      const gKey = `${conn.id}/${schema.name}/${f.label}`;
      const gOpen = filtering || isOpen(gKey, false);
      items.push({
        key: `folder:${gKey}`,
        level,
        height: rowHeight,
        open: gOpen,
        nested: true,
        render: (aria) => (
          <button
            {...aria}
            type="button"
            className="row folder"
            onClick={() => {
              code.forgetFailure(`${conn.id}/${schema.name}`);
              toggle(gKey, false);
            }}
            onContextMenu={(e) => onMenu(e, { kind: "routineFolder", conn, schema, routineKind: f.kind })}
          >
            <Chevron open={gOpen} />
            <Icon d={PATHS.folder} size={13} color="var(--text-3)" />
            <span>{f.label}</span>
            {list && <span className="count">{list.length}</span>}
          </button>
        ),
      });
      if (!gOpen) continue;
      if (!list) {
        pushNote(`note:${gKey}`, level + 1, state?.error ?? "loading…");
        continue;
      }
      for (const r of list) {
        const openIt = () => props.onOpenRoutine(conn, schema.name, f.kind, r.name);
        items.push({
          key: `routine:${gKey}/${r.name}`,
          level: level + 1,
          height: rowHeight,
          nested: true,
          render: (aria) => (
            <button
              {...aria}
              type="button"
              className="row object-row"
              title={r.name}
              onClick={(e) => {
                // As for a table: a key press always opens.
                if (openTableOn === "single" || e.detail === 0) openIt();
                else e.currentTarget.focus();
              }}
              onDoubleClick={openTableOn === "double" ? openIt : undefined}
              onContextMenu={(e) => onMenu(e, { kind: "routine", conn, schema, routineKind: f.kind, name: r.name })}
            >
              <span className="ellipsis">{r.name}</span>
            </button>
          ),
        });
      }
    }
  };

  const objectMatches = (conn: Conn) => !!serverState(conn)?.data?.some((g) => g.objects.some((o) => o.name.toLowerCase().includes(needle)));

  const pushServerObjects = (conn: Conn) => {
    if (filtering && !objectMatches(conn)) return;
    const key = serverKey(conn);
    const folderOpen = filtering || isOpen(key, false);
    items.push({
      key: `server:${key}`,
      level: 2,
      height: rowHeight,
      open: folderOpen,
      render: (aria) => (
        <button
          {...aria}
          type="button"
          className="row folder schema-row"
          onClick={() => {
            server.forgetFailure(conn.id);
            toggle(key, false);
          }}
          onContextMenu={(e) => onMenu(e, { kind: "serverFolder", conn })}
        >
          <Chevron open={folderOpen} />
          <Icon d={PATHS.folder} size={13} color="var(--text-3)" />
          <span className="ellipsis">server objects</span>
        </button>
      ),
    });
    if (!folderOpen) return;
    const state = serverState(conn);
    if (!state?.data) return pushNote(`note:${key}`, 3, state?.error ?? "loading…");
    for (const g of state.data) {
      const objects = g.objects.filter((o) => !filtering || o.name.toLowerCase().includes(needle));
      if (filtering && objects.length === 0) continue;
      const gKey = `${key}/${g.label}`;
      const gOpen = filtering || isOpen(gKey, false);
      items.push({
        key: `serverGroup:${gKey}`,
        level: 3,
        height: rowHeight,
        open: gOpen,
        nested: true,
        render: (aria) => (
          <button {...aria} type="button" className="row folder" onClick={() => toggle(gKey, false)}>
            <Chevron open={gOpen} />
            <span>{g.label}</span>
            <span className="count">{g.error ? "!" : objects.length}</span>
          </button>
        ),
      });
      if (!gOpen) continue;
      if (g.error) pushNote(`note:${gKey}`, 4, g.error);
      objects.forEach((o, i) =>
        items.push({
          // Two casts or accounts can print the same, so the place is part of the key.
          key: `object:${gKey}/${i}/${o.name}`,
          level: 4,
          height: rowHeight,
          nested: true,
          render: (aria) => (
            <div {...aria} tabIndex={-1} className="row object-row" title={o.name} onContextMenu={(e) => onMenu(e, { kind: "serverObject", conn, name: o.name })}>
              <span className="ellipsis">{o.name}</span>
              {o.detail && <span className="count">{o.detail}</span>}
            </div>
          ),
        }),
      );
    }
  };

  for (const { config, conn } of rows) {
    const busy = connecting.has(config.id);
    const connOpen = !!conn && (filtering || isOpen(conn.id, true));
    items.push({
      key: `source:${config.id}`,
      level: 1,
      height: rowHeight,
      open: conn ? connOpen : undefined,
      render: (aria) => (
        <div {...aria} className={"row conn-row" + tint(sourceColor(config)).className} style={tint(sourceColor(config)).style} onContextMenu={(e) => onMenu(e, { kind: "source", config, conn })}>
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
            {config.advanced.production && (
              <span className="prod-badge" title="Marked as production: changes ask first">
                PROD
              </span>
            )}
            {(busy || conn) && <span className="count">{busy ? "connecting…" : conn?.version}</span>}
            {/* Grey says it to the eye; this says it to a screen reader. */}
            {!busy && !conn && <span className="sr-only">not connected</span>}
          </button>
          {conn && (
            <button type="button" className="row-action" aria-label={`Disconnect ${config.name}`} title="Disconnect" onClick={() => props.onDisconnect(conn)}>
              <Icon d={PATHS.disconnect} size={14} />
            </button>
          )}
        </div>
      ),
    });
    if (!conn || !connOpen) continue;
    if (!hasSchemaLevel(conn)) {
      for (const s of conn.schema.schemas) pushTables(conn, s, 2, false);
      continue;
    }
    const own = conn.schema.schemas.filter((s) => !isSystemSchema(config.driver, s.name)).length;
    for (const s of inNameOrder(conn)) {
      if (filtering && !s.tables.some((t) => t.name.toLowerCase().includes(needle)) && !routineMatches(conn, s.name)) continue;
      const sKey = `${conn.id}/${s.name}`;
      const def = (own === 1 && !isSystemSchema(config.driver, s.name)) || s.name === conn.schema.database || s.name === "public";
      const sOpen = filtering || isOpen(sKey, def);
      items.push({
        key: `schema:${sKey}`,
        level: 2,
        height: rowHeight,
        open: sOpen,
        render: (aria) => (
          <button
            {...aria}
            type="button"
            className="row folder schema-row"
            onClick={() => {
              system.forgetFailure(sKey);
              toggle(sKey, def);
            }}
            onContextMenu={(e) => onMenu(e, { kind: "schema", conn, schema: s })}
          >
            <Chevron open={sOpen} />
            <Icon d={PATHS.layers} size={13} color="var(--text-3)" />
            <span className="ellipsis">{s.name}</span>
            {!(s.tables.length === 0 && isSystemSchema(config.driver, s.name)) && <span className="count">{s.tables.length}</span>}
          </button>
        ),
      });
      if (!sOpen) continue;
      const reading = s.tables.length === 0 && isSystemSchema(config.driver, s.name) ? system.get(sKey, originOf(conn.schema)) : undefined;
      if (reading && !reading.data) pushNote(`note:${sKey}`, 3, reading.error ?? "loading…");
      else {
        pushTables(conn, s, 3, true);
        pushRoutines(conn, s, 3);
      }
    }
    if (hasServerObjects(conn)) pushServerObjects(conn);
  }
  const places = siblingPlaces(items.map((i) => i.level));

  const focusedAt = items.findIndex((i) => i.key === focusKey);
  const virtualizer = useVirtualizer({
    count: items.length,
    getScrollElement: () => treeRef.current,
    // Rows are a pixel apart.
    estimateSize: (i) => items[i].height + 1,
    getItemKey: (i) => items[i].key,
    overscan: 12,
    // The focused row stays drawn when scrolled away, or the keyboard would lose its place.
    rangeExtractor: (range) => {
      const near = defaultRangeExtractor(range);
      return focusedAt < 0 || near.includes(focusedAt) ? near : [...near, focusedAt].sort((a, b) => a - b);
    },
  });
  useEffect(() => virtualizer.measure(), [virtualizer, rowHeight]);

  // A row the arrows moved to may only just have been drawn.
  useLayoutEffect(() => {
    if (!moveTo.current) return;
    const row = [...(treeRef.current?.querySelectorAll<HTMLElement>("[data-key]") ?? [])].find((e) => e.dataset.key === moveTo.current);
    if (!row) return;
    moveTo.current = null;
    const item = row.querySelector<HTMLElement>('[role="treeitem"]');
    (item?.querySelector<HTMLElement>(".row-main") ?? item)?.focus();
  });

  /** Arrows move through the rows; Right and Left open, close, or step to a child or parent. */
  const treeKeys = (e: React.KeyboardEvent<HTMLDivElement>) => {
    const row = (e.target as HTMLElement).closest<HTMLElement>("[data-key]");
    const at = items.findIndex((i) => i.key === row?.dataset.key);
    if (!row || at < 0) return;
    const { level, open } = items[at];
    const flip = () => (row.querySelector<HTMLElement>(".twisty[aria-label]") ?? row.querySelector<HTMLElement>(".row-main") ?? row.querySelector<HTMLElement>('[role="treeitem"]'))?.click();
    let to: number | undefined;
    switch (e.key) {
      case "ArrowDown": to = at + 1; break;
      case "ArrowUp": to = at - 1; break;
      case "Home": to = 0; break;
      case "End": to = items.length - 1; break;
      case "ArrowRight":
        if (open === false) flip();
        else if (items[at + 1]?.level > level) to = at + 1;
        break;
      case "ArrowLeft":
        if (open === true) flip();
        else for (let i = at - 1; i >= 0 && to === undefined; i--) if (items[i].level < level) to = i;
        break;
      default:
        return;
    }
    e.preventDefault();
    if (to === undefined || !items[to]) return;
    moveTo.current = items[to].key;
    setFocusKey(items[to].key);
    virtualizer.scrollToIndex(to);
  };

  const anyMatch = conns.some((c) => objectMatches(c) || c.schema.schemas.some((s) => routineMatches(c, s.name) || s.tables.some((t) => t.name.toLowerCase().includes(needle))));

  return (
    <nav className="explorer" aria-label="Database explorer">
      <div className="explorer-head">
        <span className="section-label">Database Explorer</span>
        <button type="button" className="icon-btn small" aria-label="Add data source" onClick={props.onAdd}>
          <Icon d={PATHS.plus} size={16} />
        </button>
      </div>
      <TextInput type="text" className="filter" aria-label="Filter objects" placeholder="Filter" value={filter} onChange={(e) => setFilter(e.target.value)} />
      <div className="tree" role="tree" ref={treeRef} onKeyDown={treeKeys}>
        <div className="tree-rows" role="none" style={{ height: virtualizer.getTotalSize() }}>
          {virtualizer.getVirtualItems().map((v) => {
            const item = items[v.index];
            const row = item.render({
              role: "treeitem",
              "aria-level": item.level,
              "aria-expanded": item.open,
              "aria-posinset": places[v.index].at,
              "aria-setsize": places[v.index].of,
            });
            return (
              <div key={item.key} data-key={item.key} role="none" className={"tree-slot" + (item.nested ? " nested" : "")} style={{ transform: `translateY(${v.start}px)` }} onFocus={() => setFocusKey(item.key)}>
                {row}
              </div>
            );
          })}
        </div>
        {rows.length === 0 && <p className="tree-empty">No data sources yet. Use + to add one.</p>}
        {filtering && conns.length > 0 && !anyMatch && <p className="tree-empty">Nothing matches “{filter}”.</p>}
      </div>
      {menu && <ContextMenu x={menu.x} y={menu.y} items={menuItems(menu.target)} onClose={() => setMenu(null)} />}
    </nav>
  );
}
