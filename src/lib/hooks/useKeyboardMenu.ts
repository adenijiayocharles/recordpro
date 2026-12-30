import { useEffect } from "react";
import { keepsSystemMenu } from "@/lib/hooks/useNoBrowserMenu";

export const asksForMenu = (e: Pick<KeyboardEvent, "key" | "shiftKey">) => e.key === "ContextMenu" || (e.key === "F10" && e.shiftKey);

/** What a right click on `target` would do, at the middle of it. */
export function openMenuOn(target: Element) {
  const box = target.getBoundingClientRect();
  target.dispatchEvent(new MouseEvent("contextmenu", { bubbles: true, cancelable: true, button: 2, clientX: box.left + box.width / 2, clientY: box.top + box.height / 2 }));
}

/**
 * A Mac keyboard has no menu key, so Shift+F10 (and the menu key, where there is one) opens the
 * menu of whatever has the focus. A widget with its own idea of what that is, such as the grid,
 * handles the key first and marks it handled.
 */
export function useKeyboardMenu() {
  useEffect(() => {
    const onKey = (e: KeyboardEvent) => {
      if (e.defaultPrevented || !asksForMenu(e) || !(e.target instanceof Element) || keepsSystemMenu(e.target)) return;
      e.preventDefault();
      openMenuOn(e.target);
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, []);
}
