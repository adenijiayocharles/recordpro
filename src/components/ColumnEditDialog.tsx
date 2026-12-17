import { useEffect, useId, useState } from "react";
import type { Change } from "../lib/api";
import { Icon, PATHS } from "./Icon";
import { Button, TextInput } from "./ui";

interface Props {
  mode: "rename" | "type";
  column: string;
  currentType: string;
  onCancel: () => void;
  onAdd: (change: Change) => void;
}

/** Rename a column, or change its type. Both go to pending changes; nothing runs yet. */
export function ColumnEditDialog({ mode, column, currentType, onCancel, onAdd }: Props) {
  const titleId = useId();
  const [value, setValue] = useState(mode === "rename" ? column : currentType);
  const [using, setUsing] = useState("");
  useEffect(() => {
    const onKey = (e: KeyboardEvent) => e.key === "Escape" && onCancel();
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, [onCancel]);
  const v = value.trim();
  const ready = !!v && v !== (mode === "rename" ? column : currentType);
  return (
    <div className="overlay" onMouseDown={(e) => e.target === e.currentTarget && onCancel()}>
      <form
        className="dialog sm"
        role="dialog"
        aria-modal="true"
        aria-labelledby={titleId}
        onSubmit={(e) => {
          e.preventDefault();
          if (!ready) return;
          onAdd(mode === "rename" ? { kind: "rename_column", from: column, to: v } : { kind: "change_type", name: column, data_type: v, using: using.trim() || null });
        }}
      >
        <div className="dialog-head">
          <h1 id={titleId}>{mode === "rename" ? `Rename column ${column}` : `Change type of ${column}`}</h1>
          <button type="button" className="icon-btn" aria-label="Close" onClick={onCancel}>
            <Icon d={PATHS.close} size={16} />
          </button>
        </div>
        <div className="sm-body">
          <label className="field">
            {mode === "rename" ? "New name" : "New type"}
            <TextInput type="text" className="mono" autoFocus value={value} onChange={(e) => setValue(e.target.value)} />
          </label>
          {mode === "type" && (
            <label className="field">
              USING expression (optional)
              <TextInput type="text" className="mono" value={using} onChange={(e) => setUsing(e.target.value)} placeholder={`${column}::${v || "type"}`} />
              <span className="field-note">How to convert the existing values. PostgreSQL needs it when there is no automatic conversion.</span>
            </label>
          )}
        </div>
        <div className="dialog-foot">
          <Button type="button" onClick={onCancel}>
            Cancel
          </Button>
          <Button type="submit" variant="primary" disabled={!ready}>
            Add to pending changes
          </Button>
        </div>
      </form>
    </div>
  );
}
