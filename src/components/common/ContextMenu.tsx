import { Icon, PATHS } from "@/components/common/Icon";
import { useEffect, useLayoutEffect, useRef, useState } from "react";

export type MenuItem =
  | { separator: true }
  | {
      label: string;
      onSelect?: () => void;
      /** Shown as the tooltip; a disabled item should say why. */
      hint?: string;
      disabled?: boolean;
      danger?: boolean;
      /** Shown at the right edge as a reminder; the shortcut itself is handled elsewhere. */
      shortcut?: string;
      /** A second menu that opens beside this item. */
      submenu?: MenuItem[];
    };

interface Props {
  x: number;
  y: number;
  items: MenuItem[];
  onClose: () => void;
}

export function ContextMenu({ x, y, items, onClose }: Props) {
  const ref = useRef<HTMLDivElement>(null);
  const [pos, setPos] = useState({ x, y });
  const enabled = items.flatMap((it, i) => ("separator" in it || it.disabled ? [] : [i]));
  const [focus, setFocus] = useState<number>(enabled[0] ?? -1);
  // The item whose submenu is open, and which of its entries has the focus (-1: none yet).
  const [open, setOpen] = useState<{ at: number; focus: number } | null>(null);

  // Keep the menu on screen.
  useLayoutEffect(() => {
    const el = ref.current;
    if (!el) return;
    const r = el.getBoundingClientRect();
    setPos({ x: Math.max(4, Math.min(x, window.innerWidth - r.width - 4)), y: Math.max(4, Math.min(y, window.innerHeight - r.height - 4)) });
  }, [x, y]);

  // Where the focus was, to go back to: otherwise a keyboard user starts again from the top.
  useLayoutEffect(() => {
    const before = document.activeElement;
    const menu = ref.current;
    return () => {
      if (menu?.contains(document.activeElement) && before instanceof HTMLElement && before.isConnected) before.focus();
    };
  }, []);

  useEffect(() => {
    ref.current?.focus();
    const away = (e: Event) => {
      if (!ref.current?.contains(e.target as Node)) onClose();
    };
    window.addEventListener("mousedown", away, true);
    window.addEventListener("blur", onClose);
    window.addEventListener("resize", onClose);
    window.addEventListener("wheel", onClose, { passive: true });
    return () => {
      window.removeEventListener("mousedown", away, true);
      window.removeEventListener("blur", onClose);
      window.removeEventListener("resize", onClose);
      window.removeEventListener("wheel", onClose);
    };
  }, [onClose]);

  const move = (by: number) => {
    if (enabled.length === 0) return;
    const at = enabled.indexOf(focus);
    setFocus(enabled[(at + by + enabled.length) % enabled.length]);
  };

  const choose = (i: number) => {
    const it = items[i];
    if (!it || "separator" in it || it.disabled) return;
    if (it.submenu) {
      setOpen({ at: i, focus: 0 });
      return;
    }
    onClose();
    it.onSelect?.();
  };

  const subItems = open ? (items[open.at] as { submenu: MenuItem[] }).submenu : null;
  const subEnabled = subItems ? subItems.flatMap((it, i) => ("separator" in it || it.disabled ? [] : [i])) : [];
  const moveSub = (by: number) => {
    if (!open || subEnabled.length === 0) return;
    const at = subEnabled.indexOf(open.focus);
    setOpen({ ...open, focus: subEnabled[(at + by + subEnabled.length) % subEnabled.length] });
  };
  const chooseSub = (i: number) => {
    const it = subItems?.[i];
    if (!it || "separator" in it || it.disabled) return;
    onClose();
    it.onSelect?.();
  };

  return (
    <div
      ref={ref}
      className="menu"
      role="menu"
      tabIndex={-1}
      style={{ left: pos.x, top: pos.y }}
      onContextMenu={(e) => e.preventDefault()}
      onKeyDown={(e) => {
        if (open) {
          // A submenu is open: the keys move inside it, and Left or Escape come back out.
          if (e.key === "ArrowDown") moveSub(1);
          else if (e.key === "ArrowUp") moveSub(-1);
          else if (e.key === "Enter" || e.key === " ") chooseSub(open.focus);
          else if (e.key === "ArrowLeft" || e.key === "Escape") setOpen(null);
          else return;
        } else if (e.key === "Escape") onClose();
        else if (e.key === "ArrowDown") move(1);
        else if (e.key === "ArrowUp") move(-1);
        else if (e.key === "ArrowRight" && (items[focus] as { submenu?: MenuItem[] } | undefined)?.submenu) choose(focus);
        else if (e.key === "Home") setFocus(enabled[0] ?? -1);
        else if (e.key === "End") setFocus(enabled[enabled.length - 1] ?? -1);
        else if (e.key === "Enter" || e.key === " ") choose(focus);
        else return;
        e.preventDefault();
        e.stopPropagation();
      }}
    >
      {items.map((it, i) =>
        "separator" in it ? (
          <div key={i} className="menu-sep" role="separator" />
        ) : (
          <div key={i} className="menu-row">
            <button
              type="button"
              role="menuitem"
              aria-haspopup={it.submenu ? "menu" : undefined}
              aria-expanded={it.submenu ? open?.at === i : undefined}
              className={"menu-item" + (it.danger ? " danger" : "") + (i === focus ? " focus" : "")}
              aria-disabled={it.disabled || undefined}
              title={it.hint}
              onMouseEnter={() => {
                if (it.disabled) return;
                setFocus(i);
                // Moving onto another item closes a submenu; moving onto its own item opens it.
                setOpen(it.submenu ? { at: i, focus: -1 } : null);
              }}
              onClick={() => choose(i)}
            >
              <span className="menu-label">{it.label}</span>
              {it.shortcut && <span className="menu-shortcut">{it.shortcut}</span>}
              {it.submenu && (
                <span className="menu-chevron" aria-hidden="true">
                  <Icon d={PATHS.chevron} size={12} width={2.2} />
                </span>
              )}
            </button>
            {open?.at === i && it.submenu && (
              <div
                className="menu menu-sub"
                role="menu"
                aria-label={it.label}
                ref={(el) => {
                  // Opens to the left instead when there is no room on the right.
                  if (el && el.getBoundingClientRect().right > window.innerWidth - 4) Object.assign(el.style, { left: "auto", right: "100%", marginLeft: "0", marginRight: "2px" });
                }}
              >
                {it.submenu.map((sub, j) =>
                  "separator" in sub ? (
                    <div key={j} className="menu-sep" role="separator" />
                  ) : (
                    <button
                      key={j}
                      type="button"
                      role="menuitem"
                      className={"menu-item" + (j === open.focus ? " focus" : "")}
                      aria-disabled={sub.disabled || undefined}
                      title={sub.hint}
                      onMouseEnter={() => !sub.disabled && setOpen({ at: i, focus: j })}
                      onClick={() => chooseSub(j)}
                    >
                      <span className="menu-label">{sub.label}</span>
                    </button>
                  ),
                )}
              </div>
            )}
          </div>
        ),
      )}
    </div>
  );
}
