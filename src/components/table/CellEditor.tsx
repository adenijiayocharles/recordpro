import { useRef, useState } from "react";
import { fromPickerValue, pickerKind, toPickerValue } from "@/lib/grid/datePick";
import { DatePicker } from "@/components/table/DatePicker";

/** One cell's text box. Enter or leaving it keeps the value, Escape drops it. */
export function CellEditor({ initial, dataType, typed, onCommit, onCancel }: { initial: string; dataType: string; typed?: string; onCommit: (text: string | null) => void; onCancel: () => void }) {
  // Started by typing: the typed character replaces the old value, and typing carries on after it.
  const [text, setText] = useState(typed ?? initial);
  const done = useRef(false);
  const [box, setBox] = useState<HTMLInputElement | null>(null);
  const pickerRef = useRef<HTMLDivElement>(null);
  // Date and time columns open a calendar; the text box stays, so odd values can still be typed.
  const kind = pickerKind(dataType);
  const [open, setOpen] = useState(kind !== null);
  const finish = (value: string | null) => {
    if (done.current) return;
    done.current = true;
    onCommit(value);
  };
  const picked = kind ? (toPickerValue(text, kind) ?? "") : "";
  return (
    <>
      <input
        ref={setBox}
        className="cell-input mono"
        autoFocus
        aria-label="Cell value"
        value={text}
        onFocus={(e) => (typed === undefined ? e.currentTarget.select() : e.currentTarget.setSelectionRange(e.currentTarget.value.length, e.currentTarget.value.length))}
        onChange={(e) => setText(e.target.value)}
        // Clicking the box again brings the calendar back if it was closed.
        onClick={() => kind && setOpen(true)}
        // Clicking inside the calendar moves focus there; that is not the end of the edit.
        onBlur={(e) => !pickerRef.current?.contains(e.relatedTarget as Node | null) && finish(text)}
        onKeyDown={(e) => {
          if (e.key === "Enter") finish(text);
          if (e.key === "Escape") {
            done.current = true;
            onCancel();
          }
          if (e.key === "ArrowDown" && kind) setOpen(true);
        }}
      />
      <button type="button" className="cell-null" title="Set to NULL" onMouseDown={(e) => (e.preventDefault(), finish(null))}>
        NULL
      </button>
      {kind && open && (
        <DatePicker
          ref={pickerRef}
          kind={kind}
          value={picked}
          anchor={box}
          onChange={(v) => setText(fromPickerValue(v, kind, initial))}
          onDone={(v) => finish(v === undefined ? text : fromPickerValue(v, kind, initial))}
          onClose={() => setOpen(false)}
        />
      )}
    </>
  );
}
