import type { ColumnInfo } from "@/lib/api";

/** A column the database says holds JSON (PostgreSQL json and jsonb, MySQL json, a SQLite column declared json). */
export function isJsonColumn(c: Pick<ColumnInfo, "data_type">): boolean {
  return /json/i.test(c.data_type);
}

/** Why the text is not JSON, in plain words, or null when it is. An empty text is not JSON. */
export function jsonProblem(text: string): string | null {
  if (!text.trim()) return "Empty. Write a value, or use Set NULL.";
  try {
    JSON.parse(text);
    return null;
  } catch (e) {
    return (e instanceof Error ? e.message : "Not valid JSON").replace(/^JSON\.parse: /, "");
  }
}

/**
 * Re-lay out JSON text without parsing the values, so a number such as
 * 9007199254740993 or 1.10 is kept exactly as written (JSON.stringify would
 * round or reshape it). The text must be valid JSON; anything else is returned as it is.
 */
export function layoutJson(text: string, indent: number | "tab" | null): string {
  if (jsonProblem(text) !== null) return text;
  const unit = indent === null ? "" : indent === "tab" ? "\t" : " ".repeat(indent);
  const nl = (depth: number) => (indent === null ? "" : "\n" + unit.repeat(depth));
  let out = "";
  let depth = 0;
  let i = 0;
  while (i < text.length) {
    const c = text[i];
    if (c === '"') {
      let j = i + 1;
      while (j < text.length && text[j] !== '"') j += text[j] === "\\" ? 2 : 1;
      out += text.slice(i, j + 1);
      i = j + 1;
    } else if (c === "{" || c === "[") {
      // An empty object or array stays `{}` or `[]`.
      const close = c === "{" ? "}" : "]";
      let j = i + 1;
      while (/\s/.test(text[j] ?? "")) j++;
      if (text[j] === close) {
        out += c + close;
        i = j + 1;
      } else {
        depth++;
        out += c + nl(depth);
        i++;
      }
    } else if (c === "}" || c === "]") {
      depth--;
      out += nl(depth) + c;
      i++;
    } else if (c === ",") {
      out += "," + nl(depth);
      i++;
    } else if (c === ":") {
      out += indent === null ? ":" : ": ";
      i++;
    } else if (/\s/.test(c)) {
      i++;
    } else {
      // A number, true, false or null.
      let j = i;
      while (j < text.length && !/[\s,:}\]]/.test(text[j])) j++;
      out += text.slice(i, j);
      i = j;
    }
  }
  return out;
}

/** The value as the panel first shows it: laid out when it is JSON, as it came otherwise. */
export function openJson(value: string | null | undefined, indent: number | "tab" = 2): string {
  if (value === null || value === undefined) return "";
  return layoutJson(value, indent);
}

export type JsonTokenKind = "key" | "string" | "number" | "literal" | "plain";

/** The longest text that is coloured; past this the panel shows plain text so typing stays instant. */
export const HIGHLIGHT_LIMIT = 200_000;

const TOKEN = /("(?:\\.|[^"\\\n])*"?)(\s*:)?|-?\d+(?:\.\d+)?(?:[eE][+-]?\d+)?|\b(?:true|false|null)\b/g;

/**
 * Split JSON text into coloured runs. It reads the text only for colour (it does not parse), so a
 * half-typed or invalid document is still coloured as far as it goes. The runs joined give back `text`.
 */
export function highlightJson(text: string): { kind: JsonTokenKind; text: string }[] {
  const out: { kind: JsonTokenKind; text: string }[] = [];
  const push = (kind: JsonTokenKind, t: string) => {
    if (!t) return;
    const last = out[out.length - 1];
    if (last && last.kind === kind) last.text += t;
    else out.push({ kind, text: t });
  };
  let at = 0;
  for (const m of text.matchAll(TOKEN)) {
    push("plain", text.slice(at, m.index));
    if (m[1] !== undefined) {
      push(m[2] !== undefined ? "key" : "string", m[1]);
      push("plain", m[2] ?? "");
    } else push(/^-?\d/.test(m[0]) ? "number" : "literal", m[0]);
    at = m.index + m[0].length;
  }
  push("plain", text.slice(at));
  return out;
}
