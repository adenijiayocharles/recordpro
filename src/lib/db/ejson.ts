// Reads the canonical Extended JSON the backend sends for MongoDB documents,
// so each value can be shown with its real BSON type.

export type EjsonKind = "objectid" | "string" | "number" | "date" | "bool" | "null" | "object" | "array" | "other";

export interface Described {
  kind: EjsonKind;
  /** BSON type name, such as "Int64". */
  type: string;
  /** The value as the mongo shell writes it; a short summary for containers. */
  text: string;
  /** Fields of a document or items of an array. */
  entries?: [string, unknown][];
}

const isRecord = (v: unknown): v is Record<string, unknown> => typeof v === "object" && v !== null && !Array.isArray(v);

const plural = (n: number, word: string) => `${n} ${word}${n === 1 ? "" : "s"}`;

function isoDate(millis: unknown): string {
  const date = new Date(Number(millis));
  // Dates outside what JavaScript can hold are still valid BSON.
  return Number.isNaN(date.getTime()) ? `ISODate(${String(millis)} ms)` : `ISODate("${date.toISOString().replace(".000Z", "Z")}")`;
}

/** An extended type written as `{ "$name": value }`. */
function wrapper(v: Record<string, unknown>): Described | null {
  const keys = Object.keys(v);
  if (keys.length !== 1) return null;
  const [key] = keys;
  const inner = v[key];
  const text = typeof inner === "string" ? inner : "";
  switch (key) {
    case "$oid":
      return { kind: "objectid", type: "ObjectId", text: `ObjectId("${text}")` };
    case "$numberInt":
      return { kind: "number", type: "Int32", text };
    case "$numberLong":
      // Kept as text: a 64-bit number does not fit a JavaScript number.
      return { kind: "number", type: "Int64", text };
    case "$numberDouble":
      return { kind: "number", type: "Double", text };
    case "$numberDecimal":
      return { kind: "number", type: "Decimal128", text };
    case "$date":
      return { kind: "date", type: "Date", text: isoDate(isRecord(inner) ? inner.$numberLong : inner) };
    case "$binary":
      return isRecord(inner) ? { kind: "other", type: "Binary", text: `Binary("${String(inner.base64)}", ${parseInt(String(inner.subType), 16)})` } : null;
    case "$regularExpression":
      return isRecord(inner) ? { kind: "other", type: "Regex", text: `/${String(inner.pattern)}/${String(inner.options)}` } : null;
    case "$timestamp":
      return isRecord(inner) ? { kind: "other", type: "Timestamp", text: `Timestamp(${String(inner.t)}, ${String(inner.i)})` } : null;
    case "$code":
      return { kind: "other", type: "Code", text };
    case "$symbol":
      return { kind: "string", type: "Symbol", text: JSON.stringify(text) };
    case "$minKey":
      return { kind: "other", type: "MinKey", text: "MinKey" };
    case "$maxKey":
      return { kind: "other", type: "MaxKey", text: "MaxKey" };
    case "$undefined":
      return { kind: "null", type: "Undefined", text: "undefined" };
    default:
      return null;
  }
}

export function describe(v: unknown): Described {
  if (v === null || v === undefined) return { kind: "null", type: "Null", text: "null" };
  if (typeof v === "string") return { kind: "string", type: "String", text: JSON.stringify(v) };
  if (typeof v === "boolean") return { kind: "bool", type: "Boolean", text: String(v) };
  if (typeof v === "number") return { kind: "number", type: "Double", text: String(v) };
  if (Array.isArray(v)) return { kind: "array", type: "Array", text: `[ ${plural(v.length, "item")} ]`, entries: v.map((item, i) => [String(i), item]) };
  if (!isRecord(v)) return { kind: "other", type: "Unknown", text: String(v) };
  const special = wrapper(v);
  if (special) return special;
  const entries = Object.entries(v);
  return { kind: "object", type: "Object", text: `{ ${plural(entries.length, "field")} }`, entries };
}

/** The value of `_id`, or the position, to tell documents apart. */
export function documentKey(doc: unknown, index: number): string {
  return isRecord(doc) && "_id" in doc ? JSON.stringify(doc._id) : `#${index}`;
}

/** One line naming a document: its `_id` and the first few plain values. */
export function summary(doc: unknown, count = 4): string {
  const entries = describe(doc).entries ?? [];
  const plain = entries.filter(([, v]) => !describe(v).entries).slice(0, count);
  return plain.map(([k, v]) => `${k}: ${describe(v).text}`).join(", ") || describe(doc).text;
}

/** Top-level field names across the documents, in the order first seen. */
export function fieldNames(docs: unknown[]): string[] {
  const names = new Set<string>();
  for (const doc of docs) for (const [key] of describe(doc).entries ?? []) names.add(key);
  return [...names];
}

/** A piece of highlighted text for the JSON view. */
export interface Token {
  text: string;
  kind: EjsonKind | "key" | "punct";
}

/** The document written the way the mongo shell prints it. */
export function shellTokens(value: unknown, indent = 0, out: Token[] = []): Token[] {
  const d = describe(value);
  if (!d.entries) {
    out.push({ text: d.text, kind: d.kind });
    return out;
  }
  const array = d.kind === "array";
  if (d.entries.length === 0) {
    out.push({ text: array ? "[]" : "{}", kind: "punct" });
    return out;
  }
  const pad = "  ".repeat(indent + 1);
  out.push({ text: array ? "[" : "{", kind: "punct" });
  d.entries.forEach(([key, item], i) => {
    out.push({ text: `${i ? "," : ""}\n${pad}`, kind: "punct" });
    if (!array) out.push({ text: JSON.stringify(key), kind: "key" }, { text: ": ", kind: "punct" });
    shellTokens(item, indent + 1, out);
  });
  out.push({ text: `\n${"  ".repeat(indent)}${array ? "]" : "}"}`, kind: "punct" });
  return out;
}

/** A document as editable Extended JSON text. */
export const pretty = (doc: unknown): string => JSON.stringify(doc, null, 2);

/** The `_id` of a document as Extended JSON text, or null if it has none. */
export function idText(doc: unknown): string | null {
  return isRecord(doc) && "_id" in doc ? JSON.stringify(doc._id) : null;
}

/** Why `text` cannot be sent as a document, or null if it can. */
export function documentProblem(text: string): string | null {
  if (!text.trim()) return "Write a document";
  try {
    const value: unknown = JSON.parse(text);
    return isRecord(value) ? null : "Write a document, such as { \"name\": \"Ada\" }";
  } catch (e) {
    return e instanceof Error ? e.message : "Not valid JSON";
  }
}
