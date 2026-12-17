import { useEffect, useId, useState } from "react";
import { Icon, PATHS } from "./Icon";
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
  const titleId = useId();
  const [values, setValues] = useState<Record<string, string>>(() => Object.fromEntries(fields.map((f) => [f.name, f.value])));
  useEffect(() => {
    const onKey = (e: KeyboardEvent) => e.key === "Escape" && onCancel();
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, [onCancel]);
  const ready = fields.every((f) => f.fixed || allowBlank.includes(f.name) || values[f.name].trim() !== "");
  const first = fields.find((f) => !f.fixed)?.name;
  return (
    <div className="overlay" onMouseDown={(e) => e.target === e.currentTarget && onCancel()}>
      <form
        className="dialog sm"
        role="dialog"
        aria-modal="true"
        aria-labelledby={titleId}
        onSubmit={(e) => {
          e.preventDefault();
          if (ready && !busy) onSubmit(values);
        }}
      >
        <div className="dialog-head">
          <h1 id={titleId}>{title}</h1>
          <button type="button" className="icon-btn" aria-label="Close" onClick={onCancel}>
            <Icon d={PATHS.close} size={16} />
          </button>
        </div>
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
      </form>
    </div>
  );
}
