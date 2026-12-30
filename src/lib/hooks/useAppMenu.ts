import { useEffect, useLayoutEffect, useRef } from "react";
import { listen } from "@tauri-apps/api/event";

/** What the native menu's own items ask the page to do. The ids match `IDS` in `src-tauri/src/menu.rs`. */
export interface MenuActions {
  "new-source": () => void;
  "open-file": () => void;
  import: () => void;
  settings: () => void;
  update: () => void;
  "close-tab": () => void;
  "zoom-in": () => void;
  "zoom-out": () => void;
  "zoom-reset": () => void;
}

/** Run the page's action for each click on the native menu bar. An id it does not know is ignored. */
export function useAppMenu(actions: MenuActions) {
  // Read through a ref, so the listener is added once but always calls the latest handlers.
  const latest = useRef(actions);
  useLayoutEffect(() => {
    latest.current = actions;
  });
  useEffect(() => {
    let off: (() => void) | undefined;
    let gone = false;
    listen<string>("menu", (e) => {
      const run = (latest.current as unknown as Record<string, (() => void) | undefined>)[e.payload];
      run?.();
    }).then(
      (un) => (gone ? un() : (off = un)),
      () => undefined, // not running inside the desktop shell (a plain browser)
    );
    return () => {
      gone = true;
      off?.();
    };
  }, []);
}
