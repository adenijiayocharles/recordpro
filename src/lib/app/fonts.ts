/**
 * The fonts on offer. All but the system's own and Apple's ship with the app
 * (imported in main.tsx); Apple's cannot be shipped, so only a Mac is offered them.
 */
export const APP_FONTS = {
  System: 'system-ui, -apple-system, "SF Pro Text", sans-serif',
  Inter: '"Inter Variable", Inter, system-ui, sans-serif',
  Arimo: '"Arimo Variable", Arial, sans-serif',
  "Nunito Sans": '"Nunito Sans Variable", system-ui, sans-serif',
  Gelasio: '"Gelasio Variable", Georgia, serif',
  "Helvetica Neue": '"Helvetica Neue", Helvetica, Arial, sans-serif',
  "Avenir Next": '"Avenir Next", Avenir, system-ui, sans-serif',
  Georgia: 'Georgia, "Times New Roman", serif',
  Menlo: "Menlo, ui-monospace, monospace",
} as const;

export const EDITOR_FONTS = {
  "JetBrains Mono": '"JetBrains Mono Variable", ui-monospace, monospace',
  "Source Code Pro": '"Source Code Pro Variable", ui-monospace, monospace',
  "Fira Code": '"Fira Code Variable", ui-monospace, monospace',
  "SF Mono": '"SF Mono", ui-monospace, monospace',
  Menlo: "Menlo, ui-monospace, monospace",
} as const;

export type AppFont = keyof typeof APP_FONTS;
export type EditorFont = keyof typeof EDITOR_FONTS;

const APPLE = new Set<string>(["Helvetica Neue", "Avenir Next", "Georgia", "Menlo", "SF Mono"]);

export const onMac = () => /Mac/.test(navigator.userAgent);
export const hasFont = (name: string) => onMac() || !APPLE.has(name);

/** Value and label for each font this system can show. */
export const appFonts = () =>
  (Object.keys(APP_FONTS) as AppFont[]).filter(hasFont).map((f) => [f, f === "System" && onMac() ? "System (SF Pro)" : f] as [AppFont, string]);
export const editorFonts = () => (Object.keys(EDITOR_FONTS) as EditorFont[]).filter(hasFont).map((f) => [f, f] as [EditorFont, string]);
