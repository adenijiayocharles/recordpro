import type { RedisKind } from "@/lib/api";

export const REDIS_KINDS: RedisKind[] = ["string", "hash", "list", "set", "zset"];

/** Badge colours from the design's Redis screen. */
export const KIND_COLOR: Record<string, string> = {
  string: "var(--k-9ece6a)",
  hash: "var(--k-7aa2f7)",
  list: "var(--k-ff9e64)",
  set: "var(--k-bb9af7)",
  zset: "var(--k-e0af68)",
};

export const kindColor = (kind: string) => KIND_COLOR[kind] ?? "var(--k-9aa1ad)";

/** The short badge text: STR, HASH, LIST, SET, ZSET. */
export const kindLabel = (kind: string) => (kind === "string" ? "STR" : kind.toUpperCase().slice(0, 6));

/** "28m 14s", "41s", "2d 3h" or "No expiry" for a time to live in milliseconds. */
export function formatTtl(ms: number): string {
  if (ms < 0) return "No expiry";
  const total = Math.ceil(ms / 1000);
  if (total < 60) return `${total}s`;
  const d = Math.floor(total / 86400);
  const h = Math.floor((total % 86400) / 3600);
  const m = Math.floor((total % 3600) / 60);
  const s = total % 60;
  if (d > 0) return `${d}d ${h}h`;
  if (h > 0) return `${h}h ${m}m`;
  return `${m}m ${String(s).padStart(2, "0")}s`;
}

/** How a key's length reads, by type: "6 fields", "214 items", "186 bytes". */
export function formatLength(kind: string, n: number): string {
  const unit = kind === "hash" ? "field" : kind === "string" ? "byte" : kind === "set" || kind === "zset" ? "member" : "item";
  return `${n.toLocaleString()} ${unit}${n === 1 ? "" : "s"}`;
}

/** If the text is JSON, the same JSON laid out over lines; otherwise the text itself. */
export function prettyText(text: string): string {
  const t = text.trim();
  if (!(t.startsWith("{") || t.startsWith("["))) return text;
  try {
    return JSON.stringify(JSON.parse(t), null, 2);
  } catch {
    return text;
  }
}
