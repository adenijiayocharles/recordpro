import { useEffect, useLayoutEffect, useRef } from "react";
import { getCurrentWindow } from "@tauri-apps/api/window";

/**
 * Asks before the window closes when that would lose work. `ask` shows the question and calls
 * `close` on a yes. With a listener in place the window is closed from here, so it needs the
 * `core:window:allow-destroy` permission.
 */
export function useCloseGuard(hasUnsaved: () => boolean, ask: (close: () => void) => void) {
  const latest = useRef({ hasUnsaved, ask });
  useLayoutEffect(() => {
    latest.current = { hasUnsaved, ask };
  });
  useEffect(() => {
    let gone = false;
    let off: (() => void) | undefined;
    // Outside the app (a browser, a test) there is no window to watch.
    try {
      const win = getCurrentWindow();
      void win
        .onCloseRequested((e) => {
          if (!latest.current.hasUnsaved()) return;
          e.preventDefault();
          latest.current.ask(() => void win.destroy());
        })
        .then((unlisten) => (gone ? unlisten() : (off = unlisten)));
    } catch {
      return;
    }
    return () => {
      gone = true;
      off?.();
    };
  }, []);
}
