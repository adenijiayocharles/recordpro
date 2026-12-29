import { isSystemSchema } from "@/lib/db/systemSchemas";
import type { ConnectionConfig } from "@/lib/api";
import type { Conn } from "@/lib/types";

export type SearchTab = "all" | "tables" | "columns" | "files" | "actions";
export type SearchGroup = Exclude<SearchTab, "all">;

export const SEARCH_TABS: { id: SearchTab; label: string }[] = [
  { id: "all", label: "All" },
  { id: "tables", label: "Tables" },
  { id: "columns", label: "Columns" },
  { id: "files", label: "Files" },
  { id: "actions", label: "Actions" },
];

export type ActionId = "settings" | "history" | "console" | "add" | "compare" | "diagram";

/** What opening a result does. */
export type Target =
  | { kind: "table"; connId: string; schema: string; table: string }
  | { kind: "column"; connId: string; schema: string; table: string; column: string }
  | { kind: "file"; configId: string }
  | { kind: "action"; id: ActionId };

export interface Item {
  group: SearchGroup;
  /** What is matched and shown, in the monospace face. */
  label: string;
  /** Where the label's matchable name starts, so `orders.customer_id` is matched on `customer_id` first. */
  nameFrom: number;
  detail: string;
  /** Column data type, for its icon colour. */
  type?: string;
  /** The kind of table: a view, a collection or a key group get their own words. */
  tableKind?: string;
  target: Target;
}

export interface Hit extends Item {
  /** Character ranges of `label` to highlight. */
  marks: [number, number][];
  score: number;
}

export interface Results {
  groups: { group: SearchGroup; hits: Hit[]; total: number }[];
  /** Hits in the order they appear on screen, for keyboard movement. */
  flat: Hit[];
}

const WORD_START = /[\s._\-:/]/;

/** How well `term` matches inside `label`: lower is better, null for no match; plus where it matched. */
function matchTerm(label: string, nameFrom: number, term: string): { score: number; at: number } | null {
  const lower = label.toLowerCase();
  let at = lower.indexOf(term, nameFrom);
  const inName = at >= 0;
  if (!inName) at = lower.indexOf(term);
  if (at < 0) return null;
  const rank = at === nameFrom ? 0 : at === 0 || WORD_START.test(lower[at - 1]) ? 1 : 2;
  return { score: rank * 10 + (inName ? 0 : 5) + Math.min(9, (at - nameFrom) / 10) + label.length / 1000, at };
}

/** Every space-separated word must appear. Returns null when one does not. */
export function matchItem(item: Item, query: string): Hit | null {
  const terms = query.toLowerCase().split(/\s+/).filter(Boolean);
  if (terms.length === 0) return { ...item, marks: [], score: item.label.length / 1000 };
  let score = 0;
  const marks: [number, number][] = [];
  for (const t of terms) {
    const m = matchTerm(item.label, item.nameFrom, t);
    if (!m) return null;
    score += m.score;
    marks.push([m.at, m.at + t.length]);
  }
  marks.sort((a, b) => a[0] - b[0]);
  // Overlapping marks become one, so the highlight never doubles up.
  const merged: [number, number][] = [];
  for (const m of marks) {
    const last = merged[merged.length - 1];
    if (last && m[0] <= last[1]) last[1] = Math.max(last[1], m[1]);
    else merged.push([...m]);
  }
  return { ...item, marks: merged, score };
}

const ACTION_ITEMS: { id: ActionId; label: string; detail: string }[] = [
  { id: "settings", label: "Open Settings…", detail: "Settings" },
  { id: "history", label: "Open query history", detail: "History" },
  { id: "console", label: "New query console", detail: "Console" },
  { id: "add", label: "Add data source…", detail: "Data sources" },
  { id: "compare", label: "Compare tables…", detail: "Data compare" },
  { id: "diagram", label: "Show schema diagram", detail: "Diagram" },
];

const sourceName = (c: ConnectionConfig) => c.name;

/** Everything that can be searched: tables and columns of open data sources, saved SQLite files, and actions. */
export function buildIndex(conns: Conn[], saved: ConnectionConfig[], sqlOpen: boolean): Item[] {
  const items: Item[] = [];
  const several = conns.length > 1;
  for (const c of conns) {
    const nonSql = c.config.driver === "mongodb" || c.config.driver === "redis";
    for (const s of c.schema.schemas) {
      // The server's own tables would drown the user's.
      if (isSystemSchema(c.config.driver, s.name)) continue;
      const place = (c.config.driver === "sqlite" ? "" : `${s.name} · `) + sourceName(c.config);
      for (const t of s.tables) {
        items.push({
          group: "tables",
          label: t.name,
          nameFrom: 0,
          detail: several || c.config.driver !== "sqlite" ? place : sourceName(c.config),
          tableKind: nonSql ? (c.config.driver === "redis" ? "key group" : "collection") : t.kind,
          target: { kind: "table", connId: c.id, schema: s.name, table: t.name },
        });
        for (const col of t.columns) {
          items.push({
            group: "columns",
            label: `${t.name}.${col.name}`,
            nameFrom: t.name.length + 1,
            detail: [col.data_type.toLowerCase(), several ? sourceName(c.config) : ""].filter(Boolean).join(" · "),
            type: col.data_type,
            target: { kind: "column", connId: c.id, schema: s.name, table: t.name, column: col.name },
          });
        }
      }
    }
  }
  for (const c of saved) {
    if (c.driver !== "sqlite" || !c.file) continue;
    const slash = Math.max(c.file.lastIndexOf("/"), c.file.lastIndexOf("\\"));
    items.push({
      group: "files",
      label: c.file.slice(slash + 1),
      nameFrom: 0,
      detail: slash > 0 ? c.file.slice(0, slash) : "",
      target: { kind: "file", configId: c.id },
    });
  }
  for (const a of ACTION_ITEMS) {
    // Console, compare and diagram need an open SQL data source.
    if ((a.id === "console" || a.id === "compare" || a.id === "diagram") && !sqlOpen) continue;
    items.push({ group: "actions", label: a.label, nameFrom: 0, detail: a.detail, target: { kind: "action", id: a.id } });
  }
  return items;
}

const PER_GROUP_ALL = 5;
const PER_GROUP_TAB = 100;

/** Rank the index for a query within a tab. With the All tab each kind is shown a few at a time. */
export function search(index: Item[], query: string, tab: SearchTab): Results {
  const order: SearchGroup[] = ["tables", "columns", "files", "actions"];
  const groups: Results["groups"] = [];
  for (const group of order) {
    if (tab !== "all" && tab !== group) continue;
    const hits = index
      .filter((i) => i.group === group)
      .map((i) => matchItem(i, query))
      .filter((h): h is Hit => h !== null)
      .sort((a, b) => a.score - b.score || a.label.localeCompare(b.label));
    if (hits.length === 0) continue;
    groups.push({ group, hits: hits.slice(0, tab === "all" ? PER_GROUP_ALL : PER_GROUP_TAB), total: hits.length });
  }
  return { groups, flat: groups.flatMap((g) => g.hits) };
}

/** A label cut into plain and highlighted pieces. */
export function pieces(label: string, marks: [number, number][]): { text: string; on: boolean }[] {
  const out: { text: string; on: boolean }[] = [];
  let at = 0;
  for (const [a, b] of marks) {
    if (a > at) out.push({ text: label.slice(at, a), on: false });
    out.push({ text: label.slice(a, b), on: true });
    at = b;
  }
  if (at < label.length) out.push({ text: label.slice(at), on: false });
  return out;
}
