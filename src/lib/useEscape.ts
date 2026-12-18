import { useEffect, useLayoutEffect, useRef } from "react";

/**
 * Run `onEscape` when Escape is pressed, while `enabled`. If something inside already used the
 * key (a suggestion list closing, a date picker) it is left alone and the dialog stays open.
 */
export function useEscape(onEscape: () => void, enabled = true) {
  const latest = useRef(onEscape);
  useLayoutEffect(() => {
    latest.current = onEscape;
  });
  useEffect(() => {
    if (!enabled) return;
    const onKey = (e: KeyboardEvent) => {
      if (e.key === "Escape" && !e.defaultPrevented) latest.current();
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, [enabled]);
}
