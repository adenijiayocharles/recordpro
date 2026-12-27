import { useEffect, useLayoutEffect, useRef } from "react";

/**
 * Run `onEscape` when Escape is pressed, while `enabled`. If something inside already used the
 * key (a suggestion list closing, a date picker) it is left alone and the dialog stays open.
 * `isTop` keeps one dialog's Escape from also closing what is under it.
 */
export function useEscape(onEscape: () => void, enabled = true, isTop?: () => boolean) {
  const latest = useRef({ onEscape, isTop });
  useLayoutEffect(() => {
    latest.current = { onEscape, isTop };
  });
  useEffect(() => {
    if (!enabled) return;
    const onKey = (e: KeyboardEvent) => {
      const { onEscape, isTop } = latest.current;
      if (e.key !== "Escape" || e.defaultPrevented || (isTop && !isTop())) return;
      // The dialog may be gone by the time the next listener runs, making that one the top.
      if (isTop) e.preventDefault();
      onEscape();
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, [enabled]);
}
