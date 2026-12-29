import { useState } from "react";
import { Dialog } from "@/components/dialogs/Dialog";
import { Button } from "@/components/common/ui";
import { keys } from "@/lib/app/platform";

interface Props {
  column: string;
  type: string;
  /** The cell's value; null is NULL. */
  value: string | null;
  onSave: (text: string | null) => void;
  onClose: () => void;
}

/** A cell's value in a roomy box, for text too long or too many lines for the cell itself. */
export function CellModal({ column, type, value, onSave, onClose }: Props) {
  const [text, setText] = useState(value ?? "");
  return (
    <Dialog
      title={
        <>
          Edit {column} <span className="dim mono">{type}</span>
        </>
      }
      onClose={onClose}
      className="sm"
      as="form"
      onSubmit={(e) => {
        e.preventDefault();
        onSave(text);
      }}
    >
      <div className="sm-body">
        <textarea
          className="cell-modal-text mono"
          aria-label={`Value of ${column}`}
          autoFocus
          spellCheck={false}
          value={text}
          placeholder={value === null ? "NULL" : undefined}
          onChange={(e) => setText(e.target.value)}
          onKeyDown={(e) => {
            if ((e.metaKey || e.ctrlKey) && e.key === "Enter") {
              e.preventDefault();
              onSave(text);
            }
          }}
        />
      </div>
      <div className="dialog-foot">
        <Button type="button" onClick={() => onSave(null)} title="Queue a change that sets this cell to NULL">
          Set NULL
        </Button>
        <div className="grow" />
        <Button type="button" onClick={onClose}>
          Cancel
        </Button>
        <Button type="submit" variant="primary" disabled={value !== null && text === value}>
          Save ({keys("Mod-Enter")})
        </Button>
      </div>
    </Dialog>
  );
}
