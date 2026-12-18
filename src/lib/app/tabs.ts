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

/** The tabs to the left of, to the right of, and other than the one named. */
export function neighbours(tabs: Tab[], key: string) {
  const i = tabs.findIndex((t) => t.key === key);
  const left = tabs.slice(0, i).map((t) => t.key);
  const right = tabs.slice(i + 1).map((t) => t.key);
  return { left, right, others: [...left, ...right] };
}
