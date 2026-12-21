/** Shortcuts a person can change. A binding is text such as "Mod-Shift-h"; Mod is ⌘ on a Mac and Ctrl elsewhere. */
export type ActionId = "run" | "runAll" | "format" | "settings" | "history" | "search";

export const ACTIONS: { id: ActionId; label: string; scope: string; default: string }[] = [
  { id: "run", label: "Run statement", scope: "SQL console", default: "Mod-Enter" },
  { id: "runAll", label: "Run all statements", scope: "SQL console", default: "Mod-Shift-Enter" },
  { id: "format", label: "Format SQL", scope: "SQL console", default: "Mod-Alt-l" },
  { id: "settings", label: "Open Settings", scope: "Anywhere", default: "Mod-," },
  { id: "history", label: "Open query history", scope: "Anywhere", default: "Mod-Shift-h" },
  { id: "search", label: "Search everywhere", scope: "Anywhere", default: "Mod-k" },
];

/** Shortcuts the editor has built in. They are shown for reference and cannot be changed here. */
export const FIXED: { label: string; binding: string }[] = [
  { label: "Undo", binding: "Mod-z" },
  { label: "Redo", binding: "Mod-Shift-z" },
  { label: "Comment or uncomment lines", binding: "Mod-/" },
  { label: "Select all", binding: "Mod-a" },
  { label: "Move line up or down", binding: "Alt-ArrowUp" },
  { label: "Copy line up or down", binding: "Shift-Alt-ArrowUp" },
  { label: "Delete line", binding: "Shift-Mod-k" },
];

const MODS = ["Mod", "Ctrl", "Alt", "Shift"] as const;
const isMac = () => typeof navigator !== "undefined" && /Mac|iPhone|iPad/.test(navigator.platform);

/** The binding for a key press, or null while only modifiers are down or there is no modifier to make it a shortcut. */
export function bindingFromEvent(e: Pick<KeyboardEvent, "key" | "metaKey" | "ctrlKey" | "altKey" | "shiftKey">, mac = isMac()): string | null {
  if (["Meta", "Control", "Alt", "Shift", "AltGraph", "CapsLock"].includes(e.key)) return null;
  const parts: string[] = [];
  const mod = mac ? e.metaKey : e.ctrlKey;
  if (mod) parts.push("Mod");
  if (mac && e.ctrlKey) parts.push("Ctrl");
  if (e.altKey) parts.push("Alt");
  if (e.shiftKey) parts.push("Shift");
  // A plain key (or Shift alone) would stop that key typing text, so it needs ⌘, Ctrl or Alt.
  if (!parts.some((p) => p !== "Shift")) return null;
  parts.push(e.key.length === 1 ? e.key.toLowerCase() : e.key);
  return parts.join("-");
}

export function matches(e: Pick<KeyboardEvent, "key" | "metaKey" | "ctrlKey" | "altKey" | "shiftKey">, binding: string, mac = isMac()): boolean {
  return bindingFromEvent(e, mac) === normalize(binding);
}

/** Put modifiers in one order so "Shift-Mod-h" and "Mod-Shift-h" are the same. */
export function normalize(binding: string): string {
  const parts = binding.split("-");
  // A "-" key leaves an empty last part ("Mod--").
  const key = parts[parts.length - 1] === "" ? "-" : parts[parts.length - 1];
  const mods = parts.slice(0, parts[parts.length - 1] === "" ? -2 : -1);
  const ordered = MODS.filter((m) => mods.includes(m));
  return [...ordered, key.length === 1 ? key.toLowerCase() : key].join("-");
}

/** A binding the settings file may hold: known modifiers, then one key. */
export function validBinding(v: unknown): v is string {
  if (typeof v !== "string" || v.length > 40) return false;
  const n = normalize(v);
  const parts = n === v ? n.split("-") : null;
  if (!parts) return false;
  const key = n.endsWith("--") ? "-" : parts[parts.length - 1];
  const mods = n.endsWith("--") ? parts.slice(0, -2) : parts.slice(0, -1);
  return key.length > 0 && mods.some((m) => m !== "Shift") && mods.every((m) => (MODS as readonly string[]).includes(m));
}

const GLYPH: Record<string, string> = { Mod: "⌘", Ctrl: "⌃", Alt: "⌥", Shift: "⇧", Enter: "↵", ArrowUp: "↑", ArrowDown: "↓", ArrowLeft: "←", ArrowRight: "→", Backspace: "⌫", Escape: "⎋", Tab: "⇥", " ": "Space" };

/** "Mod-Shift-h" as ⇧⌘H. Off a Mac, Mod shows as Ctrl+. */
export function show(binding: string, mac = isMac()): string {
  const n = normalize(binding);
  const parts = n.endsWith("--") ? [...n.slice(0, -2).split("-"), "-"] : n.split("-");
  const key = parts[parts.length - 1];
  const mods = parts.slice(0, -1);
  const k = GLYPH[key] ?? (key.length === 1 ? key.toUpperCase() : key);
  if (mac) {
    // macOS writes modifiers in the order ⌃ ⌥ ⇧ ⌘.
    const order = ["Ctrl", "Alt", "Shift", "Mod"];
    return order.filter((m) => mods.includes(m)).map((m) => GLYPH[m]).join("") + k;
  }
  return [...mods.map((m) => (m === "Mod" ? "Ctrl" : m)), k].join("+");
}

/** The binding in force for an action: the saved one, else the default. */
export function bindingFor(id: ActionId, keys: Partial<Record<ActionId, string>>): string {
  return keys[id] ?? ACTIONS.find((a) => a.id === id)!.default;
}

/** The action another shortcut already uses, if any, so one key never does two things. */
export function conflict(id: ActionId, binding: string, keys: Partial<Record<ActionId, string>>): string | null {
  const n = normalize(binding);
  for (const a of ACTIONS) if (a.id !== id && normalize(bindingFor(a.id, keys)) === n) return a.label;
  for (const f of FIXED) if (normalize(f.binding) === n) return f.label;
  return null;
}
