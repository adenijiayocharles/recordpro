import { useEffect } from "react";

/** Text boxes keep the system menu (Cut, Copy, Paste, spelling); nothing else does. */
export function keepsSystemMenu(target: EventTarget | null): boolean {
  if (!(target instanceof Element)) return false;
  const field = target.closest("input, textarea, [contenteditable]:not([contenteditable='false'])");
  if (!field) return false;
  // A checkbox, button or the like has no text to cut or paste.
  return !(field instanceof HTMLInputElement) || !["checkbox", "radio", "button", "submit", "range", "color", "file"].includes(field.type);
}

/**
 * The web view's own right-click menu (Reload, Back, Inspect Element) means nothing in a desktop
 * app, so it is switched off. The app's own menus still open: they handle `contextmenu` themselves.
 */
export function useNoBrowserMenu() {
  useEffect(() => {
    const onMenu = (e: MouseEvent) => {
      if (!keepsSystemMenu(e.target)) e.preventDefault();
    };
    window.addEventListener("contextmenu", onMenu);
    return () => window.removeEventListener("contextmenu", onMenu);
  }, []);
}
