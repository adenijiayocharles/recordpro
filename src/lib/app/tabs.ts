import type { TableAction } from "@/lib/api";
import type { Tab } from "@/lib/types";

/** The data source a tab belongs to. History and compare tabs belong to none. */
export function tabConnId(tab: Tab | null | undefined): string | null {
  return tab && tab.kind !== "history" && tab.kind !== "compare" ? tab.connId : null;
}

/**
 * What is left after closing the tabs in `gone`. If the open tab is one of them, `keep` (or the
 * tab now in the same place) takes over; `activeKey` is null when nothing is left. `activeChanged`
 * tells the caller the open tab moved, so it can clear anything it showed for the old one.
 */
export function afterClose(tabs: Tab[], activeKey: string | null, gone: Set<string>, keep?: string) {
  const rest = tabs.filter((t) => !gone.has(t.key));
  if (!activeKey || !gone.has(activeKey)) return { rest, activeKey, activeChanged: false };
  const index = tabs.findIndex((t) => t.key === activeKey);
  const next = (keep && rest.find((t) => t.key === keep)) || rest[Math.min(index, rest.length - 1)];
  return { rest, activeKey: next ? next.key : null, activeChanged: true };
}

/** The tabs a data source leaves behind when it goes away, and which one to show if the open tab was its own. */
export function afterDrop(tabs: Tab[], activeKey: string | null, connId: string) {
  const rest = tabs.filter((t) => tabConnId(t) !== connId);
  const active = tabs.find((t) => t.key === activeKey);
  if (tabConnId(active) !== connId) return { rest, activeKey, activeChanged: false };
  return { rest, activeKey: rest.length ? rest[rest.length - 1].key : null, activeChanged: true };
}

/** Closes the table, diagram and routine tabs of a schema that was dropped. */
export function afterSchemaDrop(tabs: Tab[], activeKey: string | null, connId: string, schema: string) {
  const gone = tabs.filter((t) => (t.kind === "table" || t.kind === "diagram" || t.kind === "routine") && t.connId === connId && t.schema === schema);
  return afterClose(tabs, activeKey, new Set(gone.map((t) => t.key)));
}

/** The tabs to the left of, to the right of, and other than the one named. */
export function neighbours(tabs: Tab[], key: string) {
  const i = tabs.findIndex((t) => t.key === key);
  const left = tabs.slice(0, i).map((t) => t.key);
  const right = tabs.slice(i + 1).map((t) => t.key);
  return { left, right, others: [...left, ...right] };
}

/**
 * What a table action does to open tabs: a dropped table's tab closes, a truncated one remounts
 * (new `epoch`, so it loads again and forgets pending edits), and a renamed one is replaced in place.
 */
export function afterTableAction(tabs: Tab[], activeKey: string | null, connId: string, schema: string, table: string, action: TableAction) {
  const key = `${connId}/${schema}/${table}`;
  const open = tabs.find((t) => t.key === key);
  if (!open || open.kind !== "table") return { rest: tabs, activeKey, activeChanged: false };
  if (action.kind === "drop_table") return afterClose(tabs, activeKey, new Set([key]));
  const newKey = action.kind === "rename_table" ? `${connId}/${schema}/${action.to}` : key;
  const leftover = tabs.find((t) => t.key === newKey);
  // Past both, so the page never reuses another tab's state (and its pending edits).
  const epoch = Math.max(open.epoch ?? 0, leftover?.kind === "table" ? (leftover.epoch ?? 0) : 0) + 1;
  const next: Tab =
    action.kind === "truncate_table"
      ? { ...open, epoch, filter: undefined }
      : { key: newKey, kind: "table", connId, schema, table: action.to, title: action.to, view: open.view, epoch };
  // A tab left over from an earlier table with the new name would clash on the key.
  const rest = tabs.filter((t) => t === open || t.key !== next.key).map((t) => (t === open ? next : t));
  const wasActive = activeKey === open.key || activeKey === next.key;
  return { rest, activeKey: wasActive ? next.key : activeKey, activeChanged: wasActive && activeKey !== next.key };
}
