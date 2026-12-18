import { useState } from "react";
import { Dialog } from "@/components/dialogs/Dialog";
import type { Change } from "@/lib/api";
import { Button, TextInput } from "@/components/common/ui";

interface Props {
  mode: "rename" | "type";
  column: string;
  currentType: string;
  onCancel: () => void;
  onAdd: (change: Change) => void;
}

/** Rename a column, or change its type. Both go to pending changes; nothing runs yet. */
export function ColumnEditDialog({ mode, column, currentType, onCancel, onAdd }: Props) {
  const [value, setValue] = useState(mode === "rename" ? column : currentType);
  const [using, setUsing] = useState("");
  const v = value.trim();
  const ready = !!v && v !== (mode === "rename" ? column : currentType);
  return (
    <Dialog
      title={mode === "rename" ? `Rename column ${column}` : `Change type of ${column}`}
      onClose={onCancel}
      className="sm"
      as="form"
      onSubmit={(e) => {
          e.preventDefault();
          if (!ready) return;
          onAdd(mode === "rename" ? { kind: "rename_column", from: column, to: v } : { kind: "change_type", name: column, data_type: v, using: using.trim() || null });
        }}
    >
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
    </Dialog>
  );
}
