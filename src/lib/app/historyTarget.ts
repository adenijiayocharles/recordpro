import type { HistoryEntry } from "@/lib/api";

interface Source {
  id: string;
  name: string;
}

/**
 * The open data source a history entry may run on, or why there is none. Names can repeat, so a
 * statement is never sent to a namesake: it goes to the source it ran on, and an older entry that
 * only has a name is used only when one source has that name.
 */
export function historyTarget<C extends { id: string; config: Source }>(
  entry: Pick<HistoryEntry, "connection" | "connection_id">,
  conns: C[],
  saved: Source[],
): { conn: C; why?: undefined } | { conn: null; why: string } {
  const all = [...saved, ...conns.map((c) => c.config)];
  let id = entry.connection_id;
  if (!id) {
    const named = new Set(all.filter((s) => s.name === entry.connection).map((s) => s.id));
    if (named.size > 1) return { conn: null, why: `Several data sources are called ${entry.connection}, and this entry does not say which` };
    id = [...named][0] ?? null;
  }
  const conn = conns.find((c) => c.id === id);
  if (conn) return { conn };
  // The sample is never saved, so it can be connected to again without being in the list.
  const exists = id === "sample" || all.some((s) => s.id === id);
  return { conn: null, why: exists || !entry.connection_id ? `Connect to ${entry.connection} first` : "The data source this ran on no longer exists" };
}
