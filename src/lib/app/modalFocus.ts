/** Where Tab goes next inside a dialog: wraps at both ends. `index` is -1 when focus is outside the list. */
export function nextTabIndex(count: number, index: number, shift: boolean): number {
  if (count <= 0) return -1;
  if (index < 0) return shift ? count - 1 : 0;
  return shift ? (index - 1 + count) % count : (index + 1) % count;
}

const FOCUSABLE = 'a[href], button:not([disabled]), input:not([disabled]), select:not([disabled]), textarea:not([disabled]), [tabindex]:not([tabindex="-1"])';

function topModal(): HTMLElement | null {
  const all = document.querySelectorAll<HTMLElement>('[aria-modal="true"]');
  return all.length ? all[all.length - 1] : null;
}

/**
 * Keeps Tab inside the open dialog and puts focus back on what opened it when
 * it closes. One listener for every dialog, since they all carry aria-modal.
 */
export function installModalFocus(): void {
  const openers: HTMLElement[] = [];
  let open = 0;

  document.addEventListener("keydown", (e) => {
    if (e.key !== "Tab") return;
    const modal = topModal();
    if (!modal) return;
    const items = [...modal.querySelectorAll<HTMLElement>(FOCUSABLE)].filter((el) => el.offsetParent !== null || el === document.activeElement);
    if (!items.length) {
      e.preventDefault();
      return;
    }
    const at = items.indexOf(document.activeElement as HTMLElement);
    // Only step in by hand at the ends or when focus has left the dialog.
    const edge = at < 0 || (e.shiftKey && at === 0) || (!e.shiftKey && at === items.length - 1);
    if (edge) {
      e.preventDefault();
      items[nextTabIndex(items.length, at, e.shiftKey)].focus();
    }
  });

  new MutationObserver(() => {
    const now = document.querySelectorAll('[aria-modal="true"]').length;
    if (now > open) {
      // Whatever had focus just before the dialog took it is where to return.
      const prior = lastOutside;
      if (prior) openers.push(prior);
    } else if (now < open) {
      const back = openers.pop();
      if (back && document.contains(back)) back.focus();
    }
    open = now;
  }).observe(document.body, { childList: true, subtree: true });

  // Track the last focused element that is not inside a dialog.
  let lastOutside: HTMLElement | null = null;
  document.addEventListener(
    "focusin",
    (e) => {
      const el = e.target as HTMLElement;
      if (!el.closest('[aria-modal="true"]')) lastOutside = el;
    },
    true,
  );
}
