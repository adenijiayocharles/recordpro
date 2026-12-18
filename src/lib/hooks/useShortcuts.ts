import { useEffect, useLayoutEffect, useRef } from "react";
import { getSettings } from "@/lib/app/settings";
import { bindingFor, matches } from "@/lib/app/keymap";

export interface ShortcutActions {
  search: () => void;
  settings: () => void;
  history: () => void;
}

/** Window-wide shortcuts: the changeable bindings from Settings, and Shift pressed twice for search. */
export function useShortcuts(actions: ShortcutActions) {
  // Read through a ref, so the listener is added once but always calls the latest handlers.
  const latest = useRef(actions);
  useLayoutEffect(() => {
    latest.current = actions;
  });
  useEffect(() => {
    // Pressing Shift twice quickly opens Search everywhere; any other key in between spoils it.
    let lastShift = 0;
    const onKey = (e: KeyboardEvent) => {
      if (e.key === "Shift") {
        if (!e.repeat) {
          const now = Date.now();
          if (now - lastShift < 400) {
            lastShift = 0;
            latest.current.search();
          } else lastShift = now;
        }
        return;
      }
      lastShift = 0;
      const keys = getSettings().keys;
      for (const action of ["search", "settings", "history"] as const) {
        if (matches(e, bindingFor(action, keys))) {
          e.preventDefault();
          latest.current[action]();
          return;
        }
      }
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, []);
}
