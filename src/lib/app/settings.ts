import { useSyncExternalStore } from "react";
import { ACTIONS, normalize, validBinding, type ActionId } from "@/lib/app/keymap";

/** The interface fonts offered: System (SF Pro) is the default, Inter ships with the app, the rest are on every Mac. */
export const APP_FONTS = {
  Inter: '"Inter Variable", Inter, system-ui, sans-serif',
  System: 'system-ui, -apple-system, "SF Pro Text", sans-serif',
  "Helvetica Neue": '"Helvetica Neue", Helvetica, Arial, sans-serif',
  "Avenir Next": '"Avenir Next", Avenir, system-ui, sans-serif',
  Georgia: 'Georgia, "Times New Roman", serif',
  Menlo: 'Menlo, ui-monospace, monospace',
} as const;
export type AppFont = keyof typeof APP_FONTS;
const APP_FONT_NAMES = Object.keys(APP_FONTS) as AppFont[];

/** Preferences that change how the app looks and behaves. Nothing secret lives here. */
export interface Settings {
  theme: "dark" | "black" | "light" | "system";
  density: "compact" | "comfortable" | "roomy";
  accent: string;
  appFont: AppFont;
  editorFont: "JetBrains Mono" | "SF Mono" | "Menlo";
  editorSize: number;
  editorLine: number;
  // Editor
  indentWith: "spaces" | "tabs";
  indentSize: number;
  keywordCase: "upper" | "lower";
  autoIndent: boolean;
  lineNumbers: boolean;
  highlightLine: boolean;
  wrapLines: boolean;
  showWhitespace: boolean;
  /** Column of the vertical guide line; 0 hides it. */
  ruler: number;
  cursor: "line" | "block" | "underline";
  closeBrackets: boolean;
  suggest: boolean;
  /** Milliseconds to wait before suggestions appear. */
  completionDelay: number;
  acceptWith: "tab" | "enter" | "both";
  // Results and data views
  nullText: "<null>" | "NULL" | "";
  numberFormat: "en" | "de" | "fr" | "raw";
  /** Digits after the point for decimal columns; -1 keeps what the database sent. */
  decimals: number;
  rowNumbers: boolean;
  dateFormat: "iso" | "dmy" | "mdy";
  timeFormat: "24" | "12";
  /** Only values that carry their own offset are converted. */
  timeZone: "database" | "local" | "utc";
  binaryAs: "hex" | "base64" | "size";
  boolAs: "text" | "mark" | "bit";
  maxColumnWidth: number;
  /** Characters of a long value shown in a cell; the full value is in the tooltip. */
  cutoff: number;
  rowHeight: "compact" | "normal" | "tall";
  zebra: boolean;
  highlightEdited: boolean;
  typeIcons: boolean;
  pinKeys: boolean;
  doubleClickEdit: boolean;
  confirmDelete: boolean;
  // Queries and history
  runSelection: boolean;
  /** Ask the database to parse statements while typing, and mark syntax errors. Nothing is run. */
  liveCheck: boolean;
  /** "manual": a console opens a transaction and keeps it until Commit or Rollback. */
  transaction: "auto" | "manual";
  isolation: "default" | "read_committed" | "repeatable_read" | "serializable";
  newReadOnly: boolean;
  newTimeout: number;
  newFetch: number;
  /** A folder searched first for pg_dump and mysqldump; empty for the usual places. */
  toolsDir: string;
  /** Days of query history to keep. */
  historyDays: 7 | 30 | 90 | 365;
  /** Look for a new version at startup and every few hours. */
  autoUpdate: boolean;
  /** Shortcuts changed from their defaults. */
  keys: Partial<Record<ActionId, string>>;
}

export const ACCENTS = ["#4c9aff", "#7dcfff", "#9ece6a", "#e0af68", "#ff9e64", "#bb9af7", "#f7768e"];

export const DEFAULTS: Settings = {
  theme: "dark",
  density: "comfortable",
  accent: "#4c9aff",
  appFont: "System",
  editorFont: "JetBrains Mono",
  editorSize: 13,
  editorLine: 22,
  indentWith: "spaces",
  indentSize: 2,
  keywordCase: "upper",
  autoIndent: true,
  lineNumbers: true,
  highlightLine: true,
  wrapLines: false,
  showWhitespace: false,
  ruler: 0,
  cursor: "line",
  closeBrackets: true,
  suggest: true,
  completionDelay: 100,
  acceptWith: "both",
  nullText: "NULL",
  numberFormat: "en",
  decimals: -1,
  rowNumbers: true,
  dateFormat: "iso",
  timeFormat: "24",
  timeZone: "database",
  binaryAs: "hex",
  boolAs: "text",
  maxColumnWidth: 600,
  cutoff: 300,
  rowHeight: "normal",
  zebra: false,
  highlightEdited: true,
  typeIcons: true,
  pinKeys: false,
  doubleClickEdit: true,
  confirmDelete: true,
  runSelection: true,
  liveCheck: true,
  transaction: "auto",
  isolation: "default",
  newReadOnly: false,
  newTimeout: 300,
  newFetch: 500,
  toolsDir: "",
  historyDays: 90,
  autoUpdate: true,
  keys: {},
};

const KEY = "recordpro.settings";

/** What is allowed for each value: a list of choices, a number range, or true/false. */
interface Range {
  lo: number;
  hi: number;
}
const range = (lo: number, hi: number): Range => ({ lo, hi });

const RULES: { [K in Exclude<keyof Settings, "keys">]: readonly Settings[K][] | Range | "bool" | "text" } = {
  theme: ["dark", "black", "light", "system"],
  density: ["compact", "comfortable", "roomy"],
  accent: ACCENTS,
  appFont: APP_FONT_NAMES,
  editorFont: ["JetBrains Mono", "SF Mono", "Menlo"],
  editorSize: range(10, 24),
  editorLine: range(14, 40),
  indentWith: ["spaces", "tabs"],
  indentSize: range(1, 8),
  keywordCase: ["upper", "lower"],
  autoIndent: "bool",
  lineNumbers: "bool",
  highlightLine: "bool",
  wrapLines: "bool",
  showWhitespace: "bool",
  ruler: range(0, 200),
  cursor: ["line", "block", "underline"],
  closeBrackets: "bool",
  suggest: "bool",
  completionDelay: range(0, 2000),
  acceptWith: ["tab", "enter", "both"],
  nullText: ["<null>", "NULL", ""],
  numberFormat: ["en", "de", "fr", "raw"],
  decimals: range(-1, 8),
  rowNumbers: "bool",
  dateFormat: ["iso", "dmy", "mdy"],
  timeFormat: ["24", "12"],
  timeZone: ["database", "local", "utc"],
  binaryAs: ["hex", "base64", "size"],
  boolAs: ["text", "mark", "bit"],
  maxColumnWidth: range(120, 1200),
  cutoff: range(20, 5000),
  rowHeight: ["compact", "normal", "tall"],
  zebra: "bool",
  highlightEdited: "bool",
  typeIcons: "bool",
  pinKeys: "bool",
  doubleClickEdit: "bool",
  confirmDelete: "bool",
  runSelection: "bool",
  liveCheck: "bool",
  transaction: ["auto", "manual"],
  isolation: ["default", "read_committed", "repeatable_read", "serializable"],
  newReadOnly: "bool",
  newTimeout: range(5, 3600),
  newFetch: range(100, 10000),
  toolsDir: "text",
  historyDays: [7, 30, 90, 365],
  autoUpdate: "bool",
};

/** Take whatever was stored and keep only values that make sense, so a hand-edited or old file cannot break the app. */
export function sanitize(raw: unknown): Settings {
  const r = (raw && typeof raw === "object" ? raw : {}) as Record<string, unknown>;
  const out: Record<string, unknown> = {};
  for (const key of Object.keys(RULES) as (keyof typeof RULES)[]) {
    const rule = RULES[key];
    const v = r[key];
    const d = DEFAULTS[key];
    if (rule === "bool") out[key] = typeof v === "boolean" ? v : d;
    else if (rule === "text") out[key] = typeof v === "string" && v.length <= 1024 ? v.trim() : d;
    else if (Array.isArray(rule)) out[key] = (rule as readonly unknown[]).includes(v) ? v : d;
    else {
      const { lo, hi } = rule as Range;
      out[key] = typeof v === "number" && Number.isFinite(v) ? Math.min(hi, Math.max(lo, Math.round(v))) : d;
    }
  }
  // Shortcuts: keep a valid one for a known action, and drop any two that clash so one key never does two things.
  const keys: Settings["keys"] = {};
  const given = (r.keys && typeof r.keys === "object" ? r.keys : {}) as Record<string, unknown>;
  const used = new Set<string>();
  for (const a of ACTIONS) {
    const v = given[a.id];
    if (validBinding(v) && v !== a.default && !used.has(v)) keys[a.id] = v;
  }
  for (const a of ACTIONS) used.add(normalize(keys[a.id] ?? a.default));
  if (used.size < ACTIONS.length) return sanitize({ ...r, keys: {} });
  out.keys = keys;
  return out as unknown as Settings;
}

function read(): Settings {
  if (typeof localStorage === "undefined") return DEFAULTS;
  try {
    return sanitize(JSON.parse(localStorage.getItem(KEY) ?? "null"));
  } catch {
    return DEFAULTS;
  }
}

let current: Settings = read();
const listeners = new Set<() => void>();

/** Put the values that CSS reads onto the page. */
export function applyToPage(s: Settings) {
  if (typeof document === "undefined") return;
  const light = s.theme === "light" || (s.theme === "system" && window.matchMedia("(prefers-color-scheme: light)").matches);
  document.documentElement.dataset.theme = light ? "light" : s.theme === "black" ? "black" : "dark";
  const root = document.documentElement.style;
  root.setProperty("--accent", s.accent);
  root.setProperty("--font-ui", APP_FONTS[s.appFont]);
  root.setProperty("--editor-font", `"${s.editorFont}", ui-monospace, monospace`);
  root.setProperty("--editor-size", `${s.editorSize}px`);
  root.setProperty("--editor-line", `${s.editorLine}px`);
  root.setProperty("--tree-row", `${{ compact: 24, comfortable: 28, roomy: 34 }[s.density]}px`);
}

export function getSettings(): Settings {
  return current;
}

export function saveSettings(next: Settings) {
  current = sanitize(next);
  try {
    localStorage.setItem(KEY, JSON.stringify(current));
  } catch {
    // The settings still apply for this session if the disk is full or storage is off.
  }
  applyToPage(current);
  listeners.forEach((l) => l());
}

const subscribe = (l: () => void) => {
  listeners.add(l);
  return () => listeners.delete(l);
};

export function useSettings(): Settings {
  return useSyncExternalStore(subscribe, getSettings);
}

applyToPage(current);

// "Match system" follows the operating system while the app is open.
if (typeof window !== "undefined" && window.matchMedia) {
  window.matchMedia("(prefers-color-scheme: light)").addEventListener("change", () => {
    if (current.theme === "system") applyToPage(current);
  });
}
