import { Channel, invoke } from "@tauri-apps/api/core";
import { getSettings } from "@/lib/app/settings";
import { guard } from "@/lib/app/production";

export interface ColumnInfo {
  name: string;
  data_type: string;
  not_null: boolean;
  primary_key: boolean;
  foreign_key: boolean;
}

export interface TableInfo {
  name: string;
  kind: "table" | "view";
  columns: ColumnInfo[];
  /** Rough number of documents in a MongoDB collection. */
  documents?: number;
}

export type ExportContents = "structure_and_data" | "structure" | "data";
export type RoutineKind = "function" | "procedure";

export interface RoutineInfo {
  name: string;
  kind: RoutineKind;
}

export interface RoutineParameter {
  name: string;
  mode: "in" | "out" | "inout";
  data_type: string;
  type_label: string;
}

export interface RoutineDetail {
  name: string;
  kind: RoutineKind;
  /** Null when the server does not let this user see the code. */
  definition: string | null;
  sql_mode: string;
  charset: string;
  collation: string;
  parameters: RoutineParameter[];
  returns: string | null;
  /** Set after a save lost the routine, so the next one creates it under these settings. */
  gone?: boolean;
}

export interface RoutineSavePlan {
  statements: string[];
  grants: string[];
  grants_unknown: boolean;
}

export type RoutineSaveOutcome =
  | { outcome: "saved"; name: string; kind: RoutineKind; warnings: string[] }
  | { outcome: "restored"; error: string; warnings: string[] }
  | { outcome: "lost"; error: string; definition: string; grants: string[] };

export interface RoutineRun {
  results: QueryResult[];
  output: QueryResult | null;
  more_results: boolean;
  error: QueryError | null;
}

export type ExportKind = "tables" | "views" | "materialized_views" | "functions" | "triggers" | "events" | "types" | "sequences" | "grants";

export interface ExportInfo {
  kinds: { kind: ExportKind; count: number }[];
  /** `[a, b]`: something of kind `a` uses something of kind `b`. */
  needs: [ExportKind, ExportKind][];
  not_included: string[];
  /** The database's dump tool, where it has one. */
  tool?: ToolStatus | null;
  tool_not_included?: string[];
}

export type ToolStatus = { state: "ready"; label: string } | { state: "unavailable"; reason: string };
export type ExportEngine = "tool" | "built_in";

export interface SchemaExportRequest {
  schema: string;
  contents: ExportContents;
  kinds: ExportKind[];
  engine: ExportEngine;
}

export interface ExportProgress {
  bytes: number;
  object: string;
}

export interface ExportReport {
  path: string;
  bytes: number;
  exporter: string;
}

export interface SchemaInfo {
  name: string;
  tables: TableInfo[];
}

export interface Schema {
  version: string;
  database: string;
  schemas: SchemaInfo[];
  /** Set by the window once it has read more into a loaded schema. */
  origin?: Schema;
}

export interface Opened {
  id: string;
  schema: Schema;
}

/** Bytes. `$hex` is left out when the value is too long to send. A very large text value
 * on a heavy table page comes the same way, marked `$text`. */
export interface Binary {
  $binary: number;
  $hex?: string;
  /** Sent in place of `$hex`, to tell whether the bytes have changed. */
  $check?: string;
  $text?: boolean;
}

/** An infinite number, which JSON cannot hold. */
export interface Infinite {
  $real: "Infinity" | "-Infinity";
}

export type Cell = string | number | boolean | Binary | Infinite | null;

export interface Page {
  rows: Cell[][];
  total: number;
}

export type SortDir = "asc" | "desc";

export interface Sort {
  column: string;
  dir: SortDir;
}

// ---- saved data sources (mirrors src-tauri/src/config.rs) ----

export type Driver = "sqlite" | "postgres" | "mysql" | "mongodb" | "redis";
export type SslMode = "disable" | "prefer" | "require" | "verify-ca" | "verify-full";
export type SshAuth = "key" | "password" | "agent";

export interface ConnectionConfig {
  id: string;
  name: string;
  driver: Driver;
  file: string | null;
  host: string;
  port: number;
  database: string;
  user: string;
  ssl: {
    enabled: boolean;
    mode: SslMode;
    ca_cert: string | null;
    client_cert: string | null;
    client_key: string | null;
  };
  ssh: {
    enabled: boolean;
    host: string;
    port: number;
    user: string;
    auth: SshAuth;
    key_file: string | null;
    keepalive_secs: number;
  };
  advanced: {
    connect_timeout_secs: number;
    query_timeout_secs: number;
    fetch_size: number;
    time_zone: string | null;
    read_only: boolean;
    /** Ask before any statement or command that changes data or structure. */
    production: boolean;
    /** The colour that marks this source in the window; blank for none. */
    color: string;
    reconnect: boolean;
    keep_alive: boolean;
    on_connect: string;
    /** Accepts a MySQL password over an unencrypted remote connection. */
    allow_insecure: boolean;
    /** MongoDB database that holds the user; blank means `admin`. */
    auth_source: string;
    /** Keep what is run on this data source in the query history. */
    record_history: boolean;
    /** What an AI assistant may do with this source. */
    ai_access: "off" | "ask" | "allow";
  };
}

/** `undefined` keeps what is stored, `""` removes it, anything else replaces it. */
export interface Secrets {
  password?: string;
  ssh_secret?: string;
}

export interface SecretStatus {
  password: boolean;
  ssh_secret: boolean;
}

// ---- running SQL ----

export type ResultColumn = ColumnInfo;

export interface QueryResult {
  columns: ColumnInfo[];
  rows: Cell[][];
  /** More rows matched than the fetch size; the rest were not read. */
  truncated: boolean;
  /** Later pages can be fetched by running the statement again. */
  pageable: boolean;
  /** Rows changed by a command; null for a query that returns rows. */
  affected: number | null;
  elapsed_ms: number;
}

export interface QueryError {
  message: string;
  code: string | null;
  /** UTF-16 offset into the statement that was sent. */
  position: number | null;
  hint: string | null;
}

export type QueryRun = { status: "ok"; result: QueryResult } | { status: "error"; error: QueryError };

export interface HistoryEntry {
  id: number;
  ts_ms: number;
  connection: string;
  /** The data source it ran on; null for entries from before this was recorded. */
  connection_id: string | null;
  database: string;
  sql: string;
  status: "ok" | "error";
  duration_ms: number;
  rows: number | null;
  message: string | null;
  /** The AI assistant that ran it; null when you did. */
  client: string | null;
}

/** A query an assistant is waiting for you to allow. */
export interface AiWaiting {
  id: string;
  /** What the assistant calls itself. */
  client: string;
  source_id: string;
  source: string;
  production: boolean;
  sql: string;
}

/** One thing an assistant asked for. */
export interface AiActivity {
  id: string;
  at_ms: number;
  client: string;
  source_id: string;
  source: string;
  action: "list_tables" | "describe_table" | "run_query" | "explain_query";
  table: string | null;
  sql: string | null;
  status: "running" | "ok" | "refused" | "failed";
  duration_ms: number | null;
}

export interface AiState {
  stopped: boolean;
  waiting: AiWaiting[];
  /** Oldest first. */
  activity: AiActivity[];
}

export type AiAnswer = "once" | "session" | "refuse";

/** Commands reject with a plain string. */
export interface ColumnDetail {
  name: string;
  data_type: string;
  not_null: boolean;
  default: string | null;
  generated: string | null;
  keys: string[];
  comment: string | null;
}

export interface IndexDetail {
  name: string;
  columns: string[];
  method: string;
  unique: boolean;
  primary: boolean;
  size_bytes: number | null;
}

export interface ForeignKey {
  name: string;
  from_schema: string;
  from_table: string;
  from_columns: string[];
  to_schema: string;
  to_table: string;
  to_columns: string[];
  on_delete: string;
  on_update: string;
}

export interface TableDetail {
  schema: string;
  name: string;
  kind: "table" | "view";
  columns: ColumnDetail[];
  indexes: IndexDetail[];
  foreign_keys: ForeignKey[];
  referenced_by: ForeignKey[];
  checks: { name: string; definition: string }[];
  stats: {
    rows_estimate: number | null;
    total_bytes: number | null;
    owner: string | null;
    last_analyzed: string | null;
    comment: string | null;
  };
}

export interface DdlOptions {
  indexes: boolean;
  comments: boolean;
  qualify: boolean;
  /** The owner (PostgreSQL) and the privileges granted on the table. */
  grants: boolean;
  /** Foreign keys as ALTER TABLE statements after the table and its indexes. PostgreSQL only. */
  fk_last: boolean;
}

export type ImportTool = "datagrip" | "dbeaver" | "tableplus" | "pgadmin" | "beekeeper";

/** One connection found in another tool: settings only, never a password. */
export interface ImportCandidate {
  name: string;
  driver: ConnectionConfig["driver"];
  host: string;
  port: number;
  database: string;
  user: string;
  file: string | null;
  /** Matches a data source that is already saved. */
  existing: boolean;
}

export interface ImportFound {
  tool: ImportTool;
  path: string;
  items: ImportCandidate[];
  skipped: number;
  error: string | null;
}

export interface PlanNode {
  label: string;
  detail: string | null;
  est_rows: number | null;
  actual_rows: number | null;
  self_ms: number | null;
  total_ms: number | null;
  loops: number | null;
  extra: [string, string][];
  children: PlanNode[];
}

export interface Plan {
  root: PlanNode | null;
  raw: string;
  planning_ms: number | null;
  execution_ms: number | null;
  analyzed: boolean;
  summary: [string, string][];
}

export type ColumnKey = "none" | "primary_key" | "unique" | "index";
export type ColumnPosition = { at: "last" } | { at: "first" } | { at: "after"; column: string };

export interface AddColumn {
  kind: "add_column";
  name: string;
  data_type: string;
  default: string | null;
  not_null: boolean;
  key: ColumnKey;
  comment: string | null;
  position: ColumnPosition;
  check: string | null;
  references: Reference | null;
}

export interface Reference {
  schema: string | null;
  table: string;
  column: string;
  on_delete: string | null;
  on_update: string | null;
}

export interface AddIndex {
  kind: "add_index";
  name: string;
  columns: string[];
  method: string | null;
  unique: boolean;
  descending: boolean;
  nulls_first: boolean | null;
  partial: string | null;
  concurrently: boolean;
  if_not_exists: boolean;
}

export interface DropColumn {
  kind: "drop_column";
  name: string;
}
export interface DropIndex {
  kind: "drop_index";
  name: string;
}
export interface RenameColumn {
  kind: "rename_column";
  from: string;
  to: string;
}
export interface ChangeType {
  kind: "change_type";
  name: string;
  data_type: string;
  using: string | null;
}

export type TableAction = { kind: "rename_table"; to: string } | { kind: "truncate_table" } | { kind: "drop_table" };

export type Change = AddColumn | AddIndex | DropColumn | DropIndex | RenameColumn | ChangeType | TableAction;

export interface Value {
  column: string;
  /** `null` is NULL. */
  value: string | Binary | Infinite | null;
}

export type RowEdit =
  /** `expect` is what the changed cells held when loaded, so a later change by someone else is not overwritten. */
  | { kind: "update"; key: Value[]; set: Value[]; expect: { column: string; cell: Cell }[] }
  | { kind: "insert"; values: Value[] }
  | { kind: "delete"; key: Value[] };

export interface CurrentRow {
  columns: string[];
  row: Cell[] | null;
}

export type ExportFormat = "csv" | "tsv" | "json" | "sql_insert" | "markdown";

export interface ExportOptions {
  format: ExportFormat;
  delimiter: string;
  quoting: "when_needed" | "always" | "never";
  null_text: string;
  encoding: "utf8" | "utf8_bom" | "latin1";
  header: boolean;
}

export type Destination = { kind: "file"; path: string; overwrite: boolean } | { kind: "clipboard" };

export interface ExportOutcome {
  rows: number;
  bytes: number;
  path: string | null;
  /** For the clipboard. */
  text: string | null;
}

export type DateFormat = "dmy" | "mdy";

export interface ColumnMapping {
  file_index: number;
  /** `null` skips the column. */
  column: string | null;
  clean_number: boolean;
  date_format: DateFormat | null;
}

export interface ImportOptions {
  empty_as_null: boolean;
}

export interface FileInfo {
  headers: string[];
  sample: string[][];
  total_rows: number;
  delimiter: string;
  encoding: string;
  guesses: { needs_number_cleanup: boolean; date_format: DateFormat | null }[];
}

export interface ImportSample {
  rows: number;
  statements: Planned[];
  problems: string[];
}

export interface CompareSide {
  id: string;
  schema: string;
  table: string;
}

export type DiffKind = "changed" | "only_left" | "only_right";

export interface DiffRow {
  kind: DiffKind;
  key: (string | null)[];
  left: (string | null)[] | null;
  right: (string | null)[] | null;
  differs: boolean[];
}

export interface Script {
  text: string;
  statements: number;
}

export interface CompareResult {
  columns: string[];
  left_only_columns: string[];
  right_only_columns: string[];
  left_rows: number;
  right_rows: number;
  identical: number;
  changed: number;
  only_left: number;
  only_right: number;
  rows: DiffRow[];
  shown: number;
  left_to_right: Script;
  right_to_left: Script;
  elapsed_ms: number;
}

export interface Planned {
  sql: string;
  label: string;
  change: number;
  no_transaction: boolean;
  /** Drops or renames something, or converts data: needs an explicit confirmation. */
  destructive: boolean;
}

export interface NewColumn {
  name: string;
  data_type: string;
  default: string | null;
  not_null: boolean;
  primary_key: boolean;
  unique: boolean;
  auto_increment: boolean;
  comment: string | null;
}

export interface Charset {
  name: string;
  default_collation: string;
  collations: string[];
}

/** A new MySQL database's encoding; null leaves it to the server. */
export interface Encoding {
  charset: string | null;
  collation: string | null;
}

export interface NewView {
  name: string;
  query: string;
}

export interface NewTable {
  name: string;
  columns: NewColumn[];
  comment: string | null;
}

export interface ApplyReport {
  statements: { sql: string; ran: boolean; error: string | null }[];
  committed: boolean;
  rolled_back: boolean;
  note: string | null;
}

export function errorMessage(e: unknown): string {
  if (typeof e === "string") return e;
  if (typeof e === "object" && e !== null && "message" in e && typeof e.message === "string") return e.message;
  return "Something went wrong";
}

/** The kind of a backend error (`"tunnel"`, `"database"`, …), or nothing for any other failure. */
export function errorCode(e: unknown): string | undefined {
  return typeof e === "object" && e !== null && "code" in e && typeof e.code === "string" ? e.code : undefined;
}

/** Run a write on a data source, after asking first if it is marked Production. */
const write = async <T>(id: string, what: string, call: (confirmed: boolean) => Promise<T>): Promise<T> => call(await guard(id, what));

/** What the production prompt says is about to happen. */
const describeChanges = (table: string, changes: Change[]) => {
  switch (changes[0]?.kind) {
    case "rename_table":
      return `rename ${table}`;
    case "truncate_table":
      return `delete every row of ${table}`;
    case "drop_table":
      return `drop ${table}`;
    default:
      return `change the structure of ${table}`;
  }
};

export interface ServerGroup {
  label: string;
  objects: { name: string; detail: string | null }[];
  /** Set when this kind could not be read, for example for lack of permission. */
  error: string | null;
}

export const api = {
  aiState: () => invoke<AiState>("ai_state"),
  aiDecide: (request: string, answer: AiAnswer) => invoke<void>("ai_decide", { request, answer }),
  aiCancel: (request: string) => invoke<void>("ai_cancel", { request }),
  aiStop: (stopped: boolean) => invoke<void>("ai_stop", { stopped }),
  aiCommand: () => invoke<string>("ai_command"),
  schemaExportInfo: (id: string, schema: string) => invoke<ExportInfo>("schema_export_info", { id, schema, toolsDir: getSettings().toolsDir }),
  schemaPreview: (id: string, request: SchemaExportRequest) => invoke<string>("schema_preview", { id, request }),
  schemaExport: (id: string, job: string, request: SchemaExportRequest, path: string, overwrite: boolean, onProgress: (p: ExportProgress) => void) => {
    const channel = new Channel<ExportProgress>();
    channel.onmessage = onProgress;
    return invoke<ExportReport>("schema_export", { id, job, request, path, overwrite, toolsDir: getSettings().toolsDir, onProgress: channel });
  },
  cancelExport: (job: string) => invoke<void>("cancel_export", { job }),
  listRoutines: (id: string, schema: string) => invoke<RoutineInfo[]>("list_routines", { id, schema }),
  routineDetail: (id: string, schema: string, name: string, kind: RoutineKind) => invoke<RoutineDetail>("routine_detail", { id, schema, name, kind }),
  previewRoutineSave: (id: string, schema: string, sql: string, original: RoutineDetail | null) => invoke<RoutineSavePlan>("preview_routine_save", { id, schema, sql, original }),
  saveRoutine: (id: string, schema: string, sql: string, original: RoutineDetail | null, acceptGrantLoss: boolean) =>
    write(id, `save a routine in ${schema}`, (confirmed) => invoke<RoutineSaveOutcome>("save_routine", { id, schema, sql, original, acceptGrantLoss, confirmed })),
  dropRoutine: (id: string, schema: string, name: string, kind: RoutineKind) => write(id, `drop ${kind} ${name}`, (confirmed) => invoke<void>("drop_routine", { id, schema, name, kind, confirmed })),
  runRoutine: (id: string, schema: string, name: string, kind: RoutineKind, args: (string | null)[], console: string) =>
    write(id, `run ${kind} ${name}`, (confirmed) => invoke<RoutineRun>("run_routine", { id, schema, name, kind, args, console, confirmed })),
  listCharsets: (id: string) => invoke<Charset[]>("list_charsets", { id }),
  previewNewSchema: (id: string, name: string, encoding: Encoding) => invoke<Planned[]>("preview_new_schema", { id, name, encoding }),
  createSchema: (id: string, name: string, encoding: Encoding) => write(id, `create ${name}`, (confirmed) => invoke<ApplyReport>("create_schema", { id, name, encoding, confirmed })),
  previewDropSchema: (id: string, name: string, cascade: boolean) => invoke<Planned[]>("preview_drop_schema", { id, name, cascade }),
  dropSchema: (id: string, name: string, cascade: boolean) => write(id, `drop ${name} and what is in it`, (confirmed) => invoke<ApplyReport>("drop_schema", { id, name, cascade, confirmed })),
  previewNewView: (id: string, schema: string, view: NewView) => invoke<Planned[]>("preview_new_view", { id, schema, view }),
  createView: (id: string, schema: string, view: NewView) => write(id, "create a view", (confirmed) => invoke<ApplyReport>("create_view", { id, schema, view, confirmed })),
  listConnections: () => invoke<ConnectionConfig[]>("list_connections"),
  stopLeftovers: () => invoke<void>("stop_leftovers"),
  logScreenError: (source: string, name: string, place: string) => invoke<void>("log_screen_error", { source, name, place }),
  importScan: () => invoke<ImportFound[]>("import_scan"),
  importReadFile: (path: string) => invoke<ImportFound>("import_read_file", { path }),
  importConnections: (items: ImportCandidate[]) => invoke<ConnectionConfig[]>("import_connections", { items }),
  secretStatus: (id: string) => invoke<SecretStatus>("secret_status", { id }),
  saveConnection: (config: ConnectionConfig, secrets: Secrets) =>
    invoke<ConnectionConfig>("save_connection", { config, secrets }),
  addSqliteFile: (path: string) => invoke<ConnectionConfig>("add_sqlite_file", { path }),
  removeConnection: (id: string) => invoke<void>("remove_connection", { id }),
  testConnection: (config: ConnectionConfig, secrets: Secrets) =>
    invoke<{ version: string; millis: number }>("test_connection", { config, secrets }),
  testTunnel: (config: ConnectionConfig, secrets: Secrets) =>
    invoke<{ description: string }>("test_tunnel", { config, secrets }),
  connect: (id: string) => invoke<Opened>("connect", { id }),
  openSample: () => invoke<Opened>("open_sample"),
  disconnect: (id: string) => invoke<void>("disconnect", { id }),
  getSchema: (id: string) => invoke<Schema>("get_schema", { id }),
  /** `knownTotal` skips counting the table again when only the page or sort changed. */
  tablePage: (id: string, schema: string, table: string, sort: Sort | null, offset: number, limit: number, knownTotal?: number, filter?: string, job: string = crypto.randomUUID()) =>
    invoke<Page>("table_page", { id, schema, table, sort, offset, limit, knownTotal, filter: filter || null, job }),
  /** Stop the table page `job` is loading. */
  /** Rows in a table, or matching `filter`. Ended by `cancelPage(job)`. */
  tableCount: (id: string, schema: string, table: string, filter: string, job: string) => invoke<number>("table_count", { id, schema, table, filter, job }),
  cancelPage: (job: string) => invoke<void>("cancel_page", { job }),
  /** Types the database defines itself (PostgreSQL enums, domains, extension types); empty for the others. */
  systemSchema: (id: string, name: string) => invoke<SchemaInfo>("system_schema", { id, name }),
  serverObjects: (id: string) => invoke<ServerGroup[]>("server_objects", { id }),
  listColumnTypes: (id: string) => invoke<string[]>("list_column_types", { id }),
  tableDetail: (id: string, schema: string, table: string) => invoke<TableDetail>("table_detail", { id, schema, table }),
  tableDdl: (id: string, schema: string, table: string, options: DdlOptions) =>
    invoke<string>("table_ddl", { id, schema, table, options }),
  schemaRelations: (id: string, schema: string) => invoke<ForeignKey[]>("schema_relations", { id, schema }),
  explainQuery: (id: string, sql: string, analyze: boolean) => invoke<Plan>("explain_query", { id, sql, analyze }),
  previewChanges: (id: string, schema: string, table: string, changes: Change[]) =>
    invoke<Planned[]>("preview_changes", { id, schema, table, changes }),
  applyChanges: (id: string, schema: string, table: string, changes: Change[], oneTransaction: boolean, confirmDestructive: boolean) =>
    write(id, describeChanges(table, changes), (confirmed) => invoke<ApplyReport>("apply_changes", { id, schema, table, changes, oneTransaction, confirmDestructive, confirmed })),
  previewNewTable: (id: string, schema: string, table: NewTable) => invoke<Planned[]>("preview_new_table", { id, schema, table }),
  createTable: (id: string, schema: string, table: NewTable) =>
    write(id, "create a table", (confirmed) => invoke<ApplyReport>("create_table", { id, schema, table, confirmed })),
  previewEdits: (id: string, schema: string, table: string, edits: RowEdit[]) => invoke<Planned[]>("preview_edits", { id, schema, table, edits }),
  applyEdits: (id: string, schema: string, table: string, edits: RowEdit[], oneTransaction: boolean) =>
    write(id, "write these row changes to the table", (confirmed) => invoke<ApplyReport>("apply_edits", { id, schema, table, edits, oneTransaction, confirmed })),
  editCurrentRows: (id: string, schema: string, table: string, edits: RowEdit[]) =>
    invoke<(CurrentRow | null)[]>("edit_current_rows", { id, schema, table, edits }),
  exportTable: (id: string, schema: string, table: string, options: ExportOptions, to: Destination) =>
    invoke<ExportOutcome>("export_table", { id, schema, table, options, to }),
  exportRows: (id: string, name: string, columns: string[], rows: Cell[][], options: ExportOptions, to: Destination) =>
    invoke<ExportOutcome>("export_rows", { id, name, columns, rows, options, to }),
  exportPreview: (id: string, name: string, columns: string[], rows: Cell[][], options: ExportOptions) =>
    invoke<string>("export_preview", { id, name, columns, rows, options }),
  saveText: (path: string, text: string, overwrite: boolean) => invoke<string>("save_text", { path, text, overwrite }),
  importInspect: (path: string, delimiter: string | null) => invoke<FileInfo>("import_inspect", { path, delimiter }),
  importSample: (id: string, schema: string, table: string, path: string, delimiter: string | null, mappings: ColumnMapping[], options: ImportOptions) =>
    invoke<ImportSample>("import_sample", { id, schema, table, path, delimiter, mappings, options }),
  importApply: (id: string, schema: string, table: string, path: string, delimiter: string | null, mappings: ColumnMapping[], options: ImportOptions, oneTransaction: boolean) =>
    write(id, "import these rows into the table", (confirmed) => invoke<ApplyReport>("import_apply", { id, schema, table, path, delimiter, mappings, options, oneTransaction, confirmed })),
  compareTables: (left: CompareSide, right: CompareSide, key: string[], leftName: string, rightName: string) =>
    invoke<CompareResult>("compare_tables", { left, right, key, leftName, rightName }),
  redisScan: (id: string, db: number, pattern: string, kind: RedisKind | null, cursor: string) => invoke<RedisScan>("redis_scan", { id, db, pattern, kind, cursor }),
  redisKey: (id: string, db: number, key: string, offset: number) => invoke<RedisKeyDetail>("redis_key", { id, db, key, offset }),
  redisEdit: (id: string, db: number, key: string, edit: RedisEdit) => write(id, "change this key", (confirmed) => invoke<void>("redis_edit", { id, db, key, edit, confirmed })),
  redisRename: (id: string, db: number, key: string, newName: string) => write(id, "rename this key", (confirmed) => invoke<void>("redis_rename", { id, db, key, newName, confirmed })),
  redisDelete: (id: string, db: number, key: string) => write(id, "delete this key", (confirmed) => invoke<void>("redis_delete", { id, db, key, confirmed })),
  redisTtl: (id: string, db: number, key: string, seconds: number | null) => write(id, "change the expiry of this key", (confirmed) => invoke<void>("redis_ttl", { id, db, key, seconds, confirmed })),
  redisCommand: (id: string, db: number, line: string, confirmed: boolean) => invoke<RedisReply>("redis_command", { id, db, line, confirmed }),
  redisMemory: (id: string) => invoke<string | null>("redis_memory", { id }),
  mongoFind: (id: string, request: FindRequest, job: string) => invoke<FindResult>("mongo_find", { id, request, job }),
  /** Returns the new `_id` as Extended JSON. */
  mongoInsert: (id: string, database: string, collection: string, document: string) => write(id, "insert this document", (confirmed) => invoke<unknown>("mongo_insert", { id, database, collection, document, confirmed })),
  /** `documentId` is the `_id` as Extended JSON text. */
  mongoReplace: (id: string, database: string, collection: string, documentId: string, document: string) =>
    write(id, "replace this document", (confirmed) => invoke<void>("mongo_replace", { id, database, collection, documentId, document, confirmed })),
  mongoDelete: (id: string, database: string, collection: string, documentId: string) => write(id, "delete this document", (confirmed) => invoke<void>("mongo_delete", { id, database, collection, documentId, confirmed })),
  mongoIndexes: (id: string, database: string, collection: string) => invoke<IndexInfo[]>("mongo_indexes", { id, database, collection }),
  mongoCreateIndex: (id: string, request: IndexRequest) => write(id, "create this index", (confirmed) => invoke<string>("mongo_create_index", { id, request, confirmed })),
  mongoDropIndex: (id: string, database: string, collection: string, name: string) => write(id, "drop this index", (confirmed) => invoke<void>("mongo_drop_index", { id, database, collection, name, confirmed })),
  mongoAggregate: (id: string, database: string, collection: string, pipeline: string, job: string) => invoke<AggregateResult>("mongo_aggregate", { id, database, collection, pipeline, job }),
  mongoExport: (id: string, request: DocumentQuery, format: DocumentFormat, encoding: ExportOptions["encoding"], to: Destination) =>
    invoke<ExportOutcome>("mongo_export", { id, request, format, encoding, to }),
  /** `console` pins one connection to that console, so BEGIN and SET last between runs. */
  cancelQuery: (id: string, console: string) => invoke<boolean>("cancel_query", { id, console }),
  stopRoutine: (id: string, console: string) => invoke<boolean>("stop_routine", { id, console }),
  runQuery: (id: string, sql: string, console?: string, skip?: number, confirmed?: boolean) =>
    invoke<QueryRun>("run_query", { id, sql, console: console ?? null, skip: skip ?? null, confirmed: confirmed ?? false }),
  /** The database's own syntax check of each statement, without running it: one answer per statement. */
  checkSql: (id: string, statements: string[]) => invoke<(QueryError | null)[]>("check_sql", { id, statements }),
  endSession: (id: string, console: string) => invoke<void>("end_session", { id, console }),
  consoleTxn: (id: string, console: string, action: "begin" | "commit" | "rollback", isolation: string) => invoke<void>("console_txn", { id, console, action, isolation }),
  historyList: (search: string | null, limit: number) => invoke<HistoryEntry[]>("history_list", { search, limit }),
  /** The new name of a damaged history file replaced at startup, if one was. */
  historySetAside: () => invoke<string | null>("history_set_aside"),
  historyClear: () => invoke<void>("history_clear"),
  historyKeep: (days: number) => invoke<void>("history_keep", { days }),
};

// ---- Redis ----

export type RedisKind = "string" | "hash" | "list" | "set" | "zset";

export interface RedisKey {
  name: string;
  /** `string`, `hash`, `list`, `set`, `zset`, or another type the server has. */
  kind: string;
  /** Milliseconds left, -1 for no expiry. */
  ttl_ms: number;
}

export interface RedisScan {
  keys: RedisKey[];
  /** "0" once the whole keyspace has been visited. */
  cursor: string;
  db_size: number;
  skipped: number;
}

export type RedisValue =
  | { shape: "text"; text: string; binary: boolean; truncated: boolean }
  | { shape: "table"; columns: [string, string]; rows: [string, string][]; truncated: boolean }
  | { shape: "note"; note: string };

export interface RedisKeyDetail {
  name: string;
  kind: string;
  ttl_ms: number;
  size: number | null;
  encoding: string | null;
  length: number;
  value: RedisValue;
}

export type RedisEdit =
  | { op: "set_string"; value: string }
  | { op: "hash_set"; field: string; value: string }
  | { op: "hash_delete"; field: string }
  | { op: "list_set"; index: number; value: string }
  | { op: "list_push"; value: string }
  | { op: "set_add"; member: string }
  | { op: "set_remove"; member: string }
  | { op: "z_add"; member: string; score: number }
  | { op: "z_remove"; member: string };

export interface RedisReply {
  text: string;
  /** The command changed data, so lists on screen are out of date. */
  changed: boolean;
  /** Set instead of running: the command needs a yes first, and this says why. */
  confirm: string | null;
}

// ---- MongoDB ----

export interface FindRequest {
  database: string;
  collection: string;
  /** Extended JSON objects; blank means none. */
  filter: string;
  sort: string;
  project: string;
  limit: number;
  skip: number;
}

export interface FindResult {
  /** Canonical Extended JSON; read it with `lib/ejson`. */
  documents: unknown[];
  matched: number | null;
  truncated: boolean;
  elapsed_ms: number;
}

export interface AggregateResult {
  documents: unknown[];
  /** More documents came back than the 1,000 shown. */
  capped: boolean;
  /** Cut short because the documents are large. */
  truncated: boolean;
  elapsed_ms: number;
}

export interface IndexInfo {
  name: string;
  /** Field and direction (`1`, `-1`) or kind (`text`, `2dsphere`). */
  keys: [string, string][];
  unique: boolean;
  sparse: boolean;
  ttl_seconds: number | null;
  /** Canonical Extended JSON. */
  partial_filter: unknown;
}

export interface IndexRequest {
  database: string;
  collection: string;
  keys: string;
  name: string;
  unique: boolean;
  sparse: boolean;
  ttl_seconds: number | null;
  partial_filter: string;
}

/** The documents a query matches, for export. */
export interface DocumentQuery {
  database: string;
  collection: string;
  filter: string;
  sort: string;
  project: string;
}

export type DocumentFormat = "json" | "json_lines" | "csv" | "tsv";

/** A blank config for a driver, with that driver's usual port. */
export function blankConfig(driver: Driver): ConnectionConfig {
  return {
    id: "",
    name: "",
    driver,
    file: null,
    host: driver === "sqlite" ? "" : "localhost",
    port: driver === "postgres" ? 5432 : driver === "mysql" ? 3306 : driver === "mongodb" ? 27017 : driver === "redis" ? 6379 : 0,
    database: "",
    user: driver === "postgres" ? "postgres" : driver === "mysql" ? "root" : "",
    ssl: { enabled: false, mode: "verify-full", ca_cert: null, client_cert: null, client_key: null },
    ssh: { enabled: false, host: "", port: 22, user: "", auth: "key", key_file: null, keepalive_secs: 30 },
    advanced: {
      connect_timeout_secs: 10,
      query_timeout_secs: getSettings().newTimeout,
      fetch_size: getSettings().newFetch,
      time_zone: null,
      read_only: getSettings().newReadOnly,
      production: false,
      color: "",
      reconnect: true,
      keep_alive: false,
      on_connect: "",
      allow_insecure: false,
      auth_source: "",
      record_history: true,
      ai_access: "off",
    },
  };
}
