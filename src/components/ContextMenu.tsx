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

  // Keep the menu on screen.
  useLayoutEffect(() => {
    const el = ref.current;
    if (!el) return;
    const r = el.getBoundingClientRect();
    setPos({ x: Math.max(4, Math.min(x, window.innerWidth - r.width - 4)), y: Math.max(4, Math.min(y, window.innerHeight - r.height - 4)) });
  }, [x, y]);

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
        if (e.key === "Escape") onClose();
        else if (e.key === "ArrowDown") move(1);
        else if (e.key === "ArrowUp") move(-1);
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
          <button
            key={i}
            type="button"
            role="menuitem"
            className={"menu-item" + (it.danger ? " danger" : "") + (i === focus ? " focus" : "")}
            aria-disabled={it.disabled || undefined}
            title={it.hint}
            onMouseEnter={() => !it.disabled && setFocus(i)}
            onClick={() => choose(i)}
          >
            {it.label}
          </button>
        ),
      )}
    </div>
  );
}
