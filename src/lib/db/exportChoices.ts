import type { ExportContents, ExportInfo, ExportKind } from "@/lib/api";

export const KIND_LABELS: Record<ExportKind, string> = {
  tables: "Tables",
  views: "Views",
  materialized_views: "Materialized views",
  functions: "Functions and procedures",
  triggers: "Triggers",
  events: "Events",
  types: "Types and domains",
  sequences: "Sequences",
  grants: "Grants and owners",
};

/** The kinds that hold rows or values, which is all "Data only" can write. */
const WITH_DATA: ExportKind[] = ["tables", "sequences"];

/** Everything the schema has, except grants and owners. */
export const initialKinds = (info: ExportInfo): Set<ExportKind> => new Set(info.kinds.map((k) => k.kind).filter((kind) => kind !== "grants"));

export const enabledKinds = (info: ExportInfo, contents: ExportContents): Set<ExportKind> =>
  new Set(info.kinds.map((k) => k.kind).filter((kind) => contents !== "data" || WITH_DATA.includes(kind)));

/** One sentence for each ticked kind that uses a kind left out. Data only creates nothing, so it has none. */
export const missingNeeds = (info: ExportInfo, chosen: Set<ExportKind>, contents: ExportContents): string[] =>
  (contents === "data" ? [] : info.needs)
    .filter(([user, used]) => chosen.has(user) && !chosen.has(used))
    .map(([user, used]) => `${KIND_LABELS[user]} use ${KIND_LABELS[used].toLowerCase()}, which are not ticked.`);

export function formatBytes(bytes: number): string {
  if (bytes < 1024) return `${bytes} bytes`;
  if (bytes < 1024 * 1024) return `${Math.round(bytes / 1024)} KB`;
  return `${(bytes / 1024 / 1024).toFixed(1)} MB`;
}
