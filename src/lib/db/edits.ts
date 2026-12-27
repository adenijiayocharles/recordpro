import type { Cell, RowEdit, Value } from "@/lib/api";
import { isBinary, isInfinite } from "@/lib/grid/binary";

type Update = Extract<RowEdit, { kind: "update" }>;
type Insert = Extract<RowEdit, { kind: "insert" }>;

/** A row's identity, from its primary key values. */
export const keyOf = (key: Value[]): string => JSON.stringify(key.map((v) => [v.column, v.value]));

/** A cell as it goes back in a key or an edit: text, or the bytes themselves. */
export const cellText = (c: Cell): Value["value"] => (c === null || isBinary(c) || isInfinite(c) ? c : String(c));

const sameValue = (a: Value["value"], b: Value["value"]) => {
  if (isBinary(a) && isBinary(b)) return a.$hex !== undefined && a.$hex === b.$hex;
  if (isInfinite(a) && isInfinite(b)) return a.$real === b.$real;
  return a === b;
};

const sameKey = (e: RowEdit, k: string) => e.kind !== "insert" && keyOf(e.key) === k;

/**
 * Set one cell of a loaded row. A value equal to the original drops that cell
 * from the edit, and an edit with nothing left disappears. Edits to other rows
 * keep their identity.
 */
export function editCell(edits: RowEdit[], key: Value[], column: string, loaded: Cell, next: Value["value"]): RowEdit[] {
  const k = keyOf(key);
  const at = edits.findIndex((e) => e.kind === "update" && sameKey(e, k));
  const current = at >= 0 ? (edits[at] as Update) : null;
  const others = (current?.set ?? []).filter((v) => v.column !== column);
  const set = sameValue(next, cellText(loaded)) ? others : [...others, { column, value: next }];
  const before = (current?.expect ?? []).filter((v) => v.column !== column);
  const expect = set.length === others.length ? before : [...before, { column, cell: loaded }];
  const rest = edits.filter((_, i) => i !== at);
  if (set.length === 0) return rest;
  const updated: Update = { kind: "update", key, set, expect };
  if (at >= 0) return edits.map((e, i) => (i === at ? updated : e));
  return [...rest, updated];
}

/** Mark a loaded row for deletion, or take the mark off. Its other edits are dropped. */
export function toggleDelete(edits: RowEdit[], key: Value[]): RowEdit[] {
  const k = keyOf(key);
  if (edits.some((e) => e.kind === "delete" && sameKey(e, k))) return edits.filter((e) => !(e.kind === "delete" && sameKey(e, k)));
  return [...edits.filter((e) => !sameKey(e, k)), { kind: "delete", key }];
}

/**
 * Mark every given loaded row for deletion (`on`), or take the marks off. Rows already
 * in the wanted state are left alone, so it never flips some rows the wrong way.
 */
export function setDeleted(edits: RowEdit[], keys: Value[][], on: boolean): RowEdit[] {
  return keys.reduce((acc, key) => {
    const k = keyOf(key);
    const marked = acc.some((e) => e.kind === "delete" && sameKey(e, k));
    return marked === on ? acc : toggleDelete(acc, key);
  }, edits);
}

export const insertsOf = (edits: RowEdit[]): Insert[] => edits.filter((e): e is Insert => e.kind === "insert");

export const addInsert = (edits: RowEdit[]): RowEdit[] => [...edits, { kind: "insert", values: [] }];

/** A new row that already has some values. */
export const addInsertValues = (edits: RowEdit[], values: Value[]): RowEdit[] => [...edits, { kind: "insert", values }];

/** Set a cell of the `ordinal`-th new row. `undefined` puts the column back to its default. */
export function editInsertCell(edits: RowEdit[], ordinal: number, column: string, next: Value["value"] | undefined): RowEdit[] {
  let n = -1;
  return edits.map((e) => {
    if (e.kind !== "insert") return e;
    n += 1;
    if (n !== ordinal) return e;
    const others = e.values.filter((v) => v.column !== column);
    return { kind: "insert", values: next === undefined ? others : [...others, { column, value: next }] };
  });
}

export function removeInsert(edits: RowEdit[], ordinal: number): RowEdit[] {
  let n = -1;
  return edits.filter((e) => {
    if (e.kind !== "insert") return true;
    n += 1;
    return n !== ordinal;
  });
}

export function summarizeEdit(e: RowEdit): string {
  const keyText = (k: Value[]) => k.map((v) => `${v.column} = ${v.value}`).join(", ");
  if (e.kind === "update") return `Update ${keyText(e.key)}: ${e.set.map((v) => v.column).join(", ")}`;
  if (e.kind === "delete") return `Delete ${keyText(e.key)}`;
  return `Insert a row${e.values.length ? ` (${e.values.map((v) => v.column).join(", ")})` : ""}`;
}
