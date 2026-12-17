import { useSyncExternalStore } from "react";

/** Preferences that change how the app looks and behaves. Nothing secret lives here. */
export interface Settings {
  theme: "dark" | "light" | "system";
  /** New data sources start with Read-only ticked. */
  newReadOnly: boolean;
  /** Days of query history to keep. */
  historyDays: 7 | 30 | 90 | 365;
  accent: string;
  editorFont: "JetBrains Mono" | "SF Mono" | "Menlo";
  editorSize: number;
  editorLine: number;
  nullText: "<null>" | "NULL" | "";
  indentWith: "spaces" | "tabs";
  indentSize: number;
  lineNumbers: boolean;
  highlightLine: boolean;
  wrapLines: boolean;
  closeBrackets: boolean;
  suggest: boolean;
}

export const ACCENTS = ["#4c9aff", "#7dcfff", "#9ece6a", "#e0af68", "#ff9e64", "#bb9af7", "#f7768e"];

export const DEFAULTS: Settings = {
  theme: "dark",
  newReadOnly: false,
  historyDays: 90,
  accent: "#4c9aff",
  editorFont: "JetBrains Mono",
  editorSize: 13,
  editorLine: 22,
  nullText: "NULL",
  indentWith: "spaces",
  indentSize: 2,
  lineNumbers: true,
  highlightLine: true,
  wrapLines: false,
  closeBrackets: true,
  suggest: true,
};

const KEY = "recordpro.settings";
const FONTS = ["JetBrains Mono", "SF Mono", "Menlo"];
const HISTORY_DAYS = [7, 30, 90, 365];
const NULLS = ["<null>", "NULL", ""];

const num = (v: unknown, lo: number, hi: number, d: number) => (typeof v === "number" && Number.isFinite(v) ? Math.min(hi, Math.max(lo, Math.round(v))) : d);
const bool = (v: unknown, d: boolean) => (typeof v === "boolean" ? v : d);

/** Take whatever was stored and keep only values that make sense, so a hand-edited or old file cannot break the app. */
export function sanitize(raw: unknown): Settings {
  const r = (raw && typeof raw === "object" ? raw : {}) as Record<string, unknown>;
  return {
    theme: r.theme === "light" || r.theme === "system" ? r.theme : "dark",
    newReadOnly: bool(r.newReadOnly, DEFAULTS.newReadOnly),
    historyDays: HISTORY_DAYS.includes(r.historyDays as number) ? (r.historyDays as Settings["historyDays"]) : DEFAULTS.historyDays,
    accent: typeof r.accent === "string" && ACCENTS.includes(r.accent) ? r.accent : DEFAULTS.accent,
    editorFont: FONTS.includes(r.editorFont as string) ? (r.editorFont as Settings["editorFont"]) : DEFAULTS.editorFont,
    editorSize: num(r.editorSize, 10, 24, DEFAULTS.editorSize),
    editorLine: num(r.editorLine, 14, 40, DEFAULTS.editorLine),
    nullText: NULLS.includes(r.nullText as string) ? (r.nullText as Settings["nullText"]) : DEFAULTS.nullText,
    indentWith: r.indentWith === "tabs" ? "tabs" : "spaces",
    indentSize: num(r.indentSize, 1, 8, DEFAULTS.indentSize),
    lineNumbers: bool(r.lineNumbers, DEFAULTS.lineNumbers),
    highlightLine: bool(r.highlightLine, DEFAULTS.highlightLine),
    wrapLines: bool(r.wrapLines, DEFAULTS.wrapLines),
    closeBrackets: bool(r.closeBrackets, DEFAULTS.closeBrackets),
    suggest: bool(r.suggest, DEFAULTS.suggest),
  };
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
  document.documentElement.dataset.theme = light ? "light" : "dark";
  const root = document.documentElement.style;
  root.setProperty("--accent", s.accent);
  root.setProperty("--editor-font", `"${s.editorFont}", ui-monospace, monospace`);
  root.setProperty("--editor-size", `${s.editorSize}px`);
  root.setProperty("--editor-line", `${s.editorLine}px`);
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
