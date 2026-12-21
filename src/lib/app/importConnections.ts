import type { ImportCandidate, ImportFound, ImportTool } from "@/lib/api";

export const TOOL_LABEL: Record<ImportTool, string> = {
  datagrip: "DataGrip",
  dbeaver: "DBeaver",
  tableplus: "TablePlus",
  pgadmin: "pgAdmin",
  beekeeper: "Beekeeper Studio",
};

const TOOL_ORDER: ImportTool[] = ["datagrip", "dbeaver", "tableplus", "pgadmin", "beekeeper"];

/** A connection and the file it was read from. */
export type ImportItem = ImportCandidate & { source: string };

/** Everything found for one tool, from one file or several. */
export interface ImportGroup {
  tool: ImportTool;
  label: string;
  items: ImportItem[];
  files: string[];
  skipped: number;
  errors: string[];
}

/** One group per tool, in a fixed order. A file listed twice counts once. */
export function groupFound(found: ImportFound[]): ImportGroup[] {
  const seen = new Set<string>();
  const groups = new Map<ImportTool, ImportGroup>();
  for (const f of found) {
    if (seen.has(f.path)) continue;
    seen.add(f.path);
    let g = groups.get(f.tool);
    if (!g) {
      g = { tool: f.tool, label: TOOL_LABEL[f.tool], items: [], files: [], skipped: 0, errors: [] };
      groups.set(f.tool, g);
    }
    g.items.push(...f.items.map((c) => ({ ...c, source: f.path })));
    g.files.push(f.path);
    g.skipped += f.skipped;
    if (f.error) g.errors.push(f.error);
  }
  return TOOL_ORDER.flatMap((t) => groups.get(t) ?? []);
}

/**
 * The rows ticked at first: what is not saved yet. DataGrip keeps data sources
 * inside each project folder, and a cloned repository can carry one that points
 * at a server its author controls, so those are never ticked for the user.
 */
export function defaultSelection(group: Pick<ImportGroup, "tool" | "items">): Set<number> {
  if (group.tool === "datagrip") return new Set();
  return new Set(group.items.flatMap((c, i) => (c.existing ? [] : [i])));
}

/** Where the connection points, for the list. */
export function addressOf(c: ImportCandidate): string {
  if (c.driver === "sqlite") return c.file ?? "";
  const host = c.host.includes(":") ? `[${c.host}]` : c.host;
  return `${host}:${c.port}` + (c.database ? ` / ${c.database}` : "");
}

export function importLabel(n: number): string {
  return n === 1 ? "Import 1 connection" : `Import ${n} connections`;
}
