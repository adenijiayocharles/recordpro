import { useCallback, useReducer } from "react";
import type { ExportSource } from "@/components/dialogs/ExportDialog";
import type { TableActionName } from "@/components/layout/tableActionItems";
import type { ConnectionConfig, RoutineKind, SchemaInfo, TableInfo } from "@/lib/api";
import type { Conn } from "@/lib/types";

/** What each dialog of the main window needs while it is open. */
export interface Dialogs {
  connect: { editing: ConnectionConfig | null };
  importConnections: true;
  settings: { at?: "updates" };
  updateAsk: true;
  search: true;
  ai: true;
  remove: ConnectionConfig;
  importData: { conn: Conn; schema: string; table: string };
  newTable: { conn: Conn; schema: string };
  newView: { conn: Conn; schema: string };
  newSchema: Conn;
  dropSchema: { conn: Conn; schema: SchemaInfo };
  exportSchema: { conn: Conn; schema: string };
  tableAction: { conn: Conn; schema: string; table: TableInfo; action: TableActionName };
  exportData: { conn: Conn; source: ExportSource };
  dropRoutine: { conn: Conn; schema: string; routineKind: RoutineKind; name: string };
  /** A write waiting for a yes on a production data source. */
  production: { what: string; answer: (yes: boolean) => void };
}

type Action = { [K in keyof Dialogs]: { name: K; value: Dialogs[K] | undefined } }[keyof Dialogs];

/** A value opens the dialog, `undefined` closes it. */
export function dialogReducer(open: Partial<Dialogs>, { name, value }: Action): Partial<Dialogs> {
  if (value === undefined) {
    if (!(name in open)) return open;
    const rest = { ...open };
    delete rest[name];
    return rest;
  }
  return { ...open, [name]: value };
}

export function useDialogs() {
  const [open, dispatch] = useReducer(dialogReducer, {});
  const show = useCallback(<K extends keyof Dialogs>(name: K, value: Dialogs[K]) => dispatch({ name, value } as Action), []);
  const close = useCallback((name: keyof Dialogs) => dispatch({ name, value: undefined }), []);
  return { open, show, close };
}
