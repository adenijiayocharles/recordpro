import { useState } from "react";
import { Dialog } from "./Dialog";
import { Button, TextInput } from "./ui";

export interface FormField {
  name: string;
  label: string;
  value: string;
  multiline?: boolean;
  /** Shown but not editable, for the part of an entry that identifies it. */
  fixed?: boolean;
  note?: string;
  placeholder?: string;
}

interface Props {
  title: string;
  fields: FormField[];
  submitLabel: string;
  /// Why the last attempt failed, shown inside the dialog.
  error: string | null;
  busy: boolean;
  /// Whether a blank value is acceptable for each field name (default: not).
  allowBlank?: string[];
  onSubmit: (values: Record<string, string>) => void;
  onCancel: () => void;
}

/** A small form for one Redis change: a few labelled boxes and a button. */
export function RedisFormDialog({ title, fields, submitLabel, error, busy, allowBlank = [], onSubmit, onCancel }: Props) {
  const [values, setValues] = useState<Record<string, string>>(() => Object.fromEntries(fields.map((f) => [f.name, f.value])));
  const ready = fields.every((f) => f.fixed || allowBlank.includes(f.name) || values[f.name].trim() !== "");
  const first = fields.find((f) => !f.fixed)?.name;
  return (
    <Dialog
      title={title}
      onClose={onCancel}
      className="sm"
      as="form"
      onSubmit={(e) => {
          e.preventDefault();
          if (ready && !busy) onSubmit(values);
        }}
    >
        <div className="sm-body">
          {fields.map((f) => (
            <label className="field" key={f.name}>
              {f.label}
              {f.multiline ? (
                <textarea
                  className="mono redis-textarea"
                  rows={8}
                  spellCheck={false}
                  autoFocus={f.name === first}
                  value={values[f.name]}
                  readOnly={f.fixed}
                  placeholder={f.placeholder}
                  onChange={(e) => setValues((v) => ({ ...v, [f.name]: e.target.value }))}
                />
              ) : (
                <TextInput
                  type="text"
                  className="mono"
                  spellCheck={false}
                  autoComplete="off"
                  autoFocus={f.name === first}
                  value={values[f.name]}
                  readOnly={f.fixed}
                  placeholder={f.placeholder}
                  onChange={(e) => setValues((v) => ({ ...v, [f.name]: e.target.value }))}
                />
              )}
              {f.note && <span className="field-note">{f.note}</span>}
            </label>
          ))}
          {error && (
            <div className="banner error" role="alert">
              {error}
            </div>
          )}
        </div>
        <div className="dialog-foot">
          <Button type="button" onClick={onCancel}>
            Cancel
          </Button>
          <Button type="submit" variant="primary" disabled={!ready || busy}>
            {busy ? "Saving…" : submitLabel}
          </Button>
        </div>
    </Dialog>
  );
}
