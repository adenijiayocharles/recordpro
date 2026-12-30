import { Icon, PATHS } from "@/components/common/Icon";
import { forwardRef, useLayoutEffect, useState } from "react";
import { createPortal } from "react-dom";
import { dateText, monthGrid, splitPicked, type PickerKind } from "@/lib/grid/datePick";

const MONTHS = ["January", "February", "March", "April", "May", "June", "July", "August", "September", "October", "November", "December"];
const DAYS = ["Su", "Mo", "Tu", "We", "Th", "Fr", "Sa"];
const WIDTH = 252;

interface Props {
  kind: PickerKind;
  /** The current value as the picker writes it: "2024-03-05", "2024-03-05T10:20:30" or "10:20:30". */
  value: string;
  /** The box the picker hangs from. */
  anchor: HTMLElement | null;
  onChange: (picked: string) => void;
  /** Finish the edit. A day picked in a date-only column is passed along, because state has not caught up yet. */
  onDone: (picked?: string) => void;
  onClose: () => void;
}

const two = (n: number, max: number) => String(Math.min(max, Math.max(0, n || 0))).padStart(2, "0");

/**
 * A small calendar (and clock) under a cell being edited. It is drawn here rather
 * than left to the browser's own date field, which has no popup in every webview.
 */
export const DatePicker = forwardRef<HTMLDivElement, Props>(function DatePicker({ kind, value, anchor, onChange, onDone, onClose }, ref) {
  const { date, time } = splitPicked(value);
  const today = new Date();
  const shown = date || dateText(today.getFullYear(), today.getMonth(), today.getDate());
  const [view, setView] = useState({ y: Number(shown.slice(0, 4)), m: Number(shown.slice(5, 7)) - 1 });
  const [pos, setPos] = useState<{ top: number; left: number } | null>(null);

  // Sits under the cell and follows it when the grid scrolls (focusing the cell can itself
  // scroll the grid, so closing on scroll would shut the picker the moment it opened).
  useLayoutEffect(() => {
    if (!anchor) return;
    const height = kind === "time" ? 120 : kind === "date" ? 290 : 330;
    const place = () => {
      if (!anchor.isConnected) return onClose();
      const r = anchor.getBoundingClientRect();
      const top = r.bottom + 4 + height > window.innerHeight ? Math.max(4, r.top - height - 4) : r.bottom + 4;
      setPos({ top, left: Math.max(4, Math.min(r.left, window.innerWidth - WIDTH - 4)) });
    };
    place();
    window.addEventListener("scroll", place, true);
    window.addEventListener("resize", place);
    return () => {
      window.removeEventListener("scroll", place, true);
      window.removeEventListener("resize", place);
    };
  }, [anchor, kind, onClose]);

  const [hh, mm, ss] = time.split(":");
  const setTime = (h: string, m: string, s: string) => onChange(kind === "time" ? `${h}:${m}:${s}` : `${date || shown}T${h}:${m}:${s}`);
  const pickDay = (text: string) => (kind === "date" ? onChange(text) : onChange(`${text}T${time}`));
  const step = (by: number) => setView((v) => ({ y: v.y + Math.floor((v.m + by) / 12), m: (v.m + by + 12) % 12 }));

  if (!pos) return null;
  return createPortal(
    <div
      ref={ref}
      className="datepicker"
      role="dialog"
      aria-label={kind === "time" ? "Choose a time" : "Choose a date"}
      style={{ top: pos.top, left: pos.left, width: WIDTH }}
      // Keep focus in the cell's text box when clicking the calendar itself.
      onMouseDown={(e) => !(e.target instanceof HTMLInputElement) && e.preventDefault()}
    >
      {kind !== "time" && (
        <>
          <div className="dp-head">
            <button type="button" aria-label="Previous month" onClick={() => step(-1)}>
              <Icon d={PATHS.chevronLeft} size={14} width={2.2} />
            </button>
            <b>{MONTHS[view.m]} {view.y}</b>
            <button type="button" aria-label="Next month" onClick={() => step(1)}>
              <Icon d={PATHS.chevron} size={14} width={2.2} />
            </button>
          </div>
          <div className="dp-grid" role="grid">
            {DAYS.map((d) => (
              <span key={d} className="dp-dow">{d}</span>
            ))}
            {monthGrid(view.y, view.m).map((c) => (
              <button
                key={c.text}
                type="button"
                className={"dp-day" + (c.inMonth ? "" : " out") + (c.text === date ? " sel" : "") + (c.text === dateText(today.getFullYear(), today.getMonth(), today.getDate()) ? " today" : "")}
                aria-label={c.text}
                aria-pressed={c.text === date}
                onClick={() => (kind === "date" ? onDone(c.text) : pickDay(c.text))}
              >
                {c.d}
              </button>
            ))}
          </div>
        </>
      )}
      {kind !== "date" && (
        <div
          className="dp-time"
          // Tabbing or clicking out of the clock to somewhere else ends the edit.
          onBlur={(e) => {
            const next = e.relatedTarget as Node | null;
            if (!next || (!e.currentTarget.closest(".datepicker")?.contains(next) && next !== anchor)) onDone();
          }}
        >
          <span className="dim">Time</span>
          <input aria-label="Hours" inputMode="numeric" value={hh} onChange={(e) => setTime(two(Number(e.target.value.replace(/\D/g, "").slice(-2)), 23), mm, ss)} onFocus={(e) => e.currentTarget.select()} />:
          <input aria-label="Minutes" inputMode="numeric" value={mm} onChange={(e) => setTime(hh, two(Number(e.target.value.replace(/\D/g, "").slice(-2)), 59), ss)} onFocus={(e) => e.currentTarget.select()} />:
          <input aria-label="Seconds" inputMode="numeric" value={ss} onChange={(e) => setTime(hh, mm, two(Number(e.target.value.replace(/\D/g, "").slice(-2)), 59))} onFocus={(e) => e.currentTarget.select()} />
        </div>
      )}
      <div className="dp-foot">
        <button
          type="button"
          onClick={() => {
            const n = new Date();
            const t = dateText(n.getFullYear(), n.getMonth(), n.getDate());
            const clock = `${two(n.getHours(), 23)}:${two(n.getMinutes(), 59)}:${two(n.getSeconds(), 59)}`;
            onChange(kind === "date" ? t : kind === "time" ? clock : `${t}T${clock}`);
            setView({ y: n.getFullYear(), m: n.getMonth() });
          }}
        >
          {kind === "date" ? "Today" : "Now"}
        </button>
        {kind !== "date" && (
          <button type="button" className="primary-lite" onClick={() => onDone()}>
            Done
          </button>
        )}
      </div>
    </div>,
    document.body,
  );
});
