import { useEffect } from "react";

/**
 * Give an icon-only control a tooltip: a button or link with an accessible name but no visible text
 * and no title of its own shows that name on hover. Returns true when it set one.
 */
export function addIconTooltip(target: EventTarget | null): boolean {
  if (!(target instanceof Element)) return false;
  const el = target.closest("button, a, [role='button']");
  if (!el || el.hasAttribute("title")) return false;
  const name = el.getAttribute("aria-label")?.trim();
  if (!name || el.textContent?.trim()) return false;
  el.setAttribute("title", name);
  return true;
}

/**
 * Every icon button in the app gets a hover tooltip from its accessible name, so a new one cannot
 * be forgotten. Controls that set their own `title` (with a shortcut or a reason) keep it.
 */
export function useIconTooltips() {
  useEffect(() => {
    const onOver = (e: MouseEvent) => {
      addIconTooltip(e.target);
    };
    document.addEventListener("mouseover", onOver, true);
    return () => document.removeEventListener("mouseover", onOver, true);
  }, []);
}
