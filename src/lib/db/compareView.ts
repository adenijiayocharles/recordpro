import type { ColumnInfo } from "@/lib/api";

/** Column names in both tables, in the first table's order, matched without regard to case. */
export function sharedColumns(left: ColumnInfo[], right: ColumnInfo[]): ColumnInfo[] {
  const theirs = new Set(right.map((c) => c.name.toLowerCase()));
  return left.filter((c) => theirs.has(c.name.toLowerCase()));
}

/** The key to match rows on: the first table's primary key if the second has it too, else nothing. */
export function defaultKey(left: ColumnInfo[], right: ColumnInfo[]): string[] {
  const shared = new Set(sharedColumns(left, right).map((c) => c.name.toLowerCase()));
  const pk = left.filter((c) => c.primary_key).map((c) => c.name);
  return pk.length > 0 && pk.every((n) => shared.has(n.toLowerCase())) ? pk : [];
}


/** `old → new`, with NULL written out. */
export function changeText(from: string | null, to: string | null): string {
  const show = (v: string | null) => (v === null ? "NULL" : v === "" ? "''" : v);
  return `${show(from)} → ${show(to)}`;
}
