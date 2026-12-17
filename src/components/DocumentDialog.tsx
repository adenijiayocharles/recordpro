import { useEffect, useId, useRef, useState } from "react";
import { errorMessage } from "../lib/api";
import { documentProblem } from "../lib/ejson";
import { Icon, PATHS } from "./Icon";
import { Button } from "./ui";

interface Props {
  title: string;
  /** Extended JSON to start from. */
  initial: string;
  /** Where the caret starts; the top by default. */
  caret?: number;
  submitLabel: string;
  /** Shown under the box. */
  note: string;
  /** Saves the text; throws to keep the dialog open with the message. */
  onSubmit: (text: string) => Promise<void>;
  onClose: () => void;
}

/** A box for one document written as Extended JSON, used to insert and to edit. */
export function DocumentDialog({ title, initial, caret = 0, submitLabel, note, onSubmit, onClose }: Props) {
  const titleId = useId();
  const [text, setText] = useState(initial);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const box = useRef<HTMLTextAreaElement>(null);
  const problem = documentProblem(text);
  const changed = text !== initial;

  useEffect(() => {
    box.current?.focus();
    box.current?.setSelectionRange(caret, caret);
    // Only on opening: later edits keep wherever the caret is.
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, []);

  const save = async () => {
    if (busy || problem) return;
    setBusy(true);
    setError(null);
    try {
      await onSubmit(text);
    } catch (e) {
      setError(errorMessage(e));
      setBusy(false);
    }
  };

  useEffect(() => {
    const onKey = (e: KeyboardEvent) => e.key === "Escape" && !busy && onClose();
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, [onClose, busy]);

  return (
    <div className="overlay" onMouseDown={(e) => e.target === e.currentTarget && !busy && onClose()}>
      <div className="dialog doc-dialog" role="dialog" aria-modal="true" aria-labelledby={titleId}>
        <div className="dialog-head">
          <h1 id={titleId}>{title}</h1>
          <button type="button" className="icon-btn" aria-label="Close" disabled={busy} onClick={onClose}>
            <Icon d={PATHS.close} size={16} />
          </button>
        </div>
        <div className="doc-dialog-body">
          <textarea
            ref={box}
            className="doc-editor mono"
            aria-label="Document"
            aria-invalid={problem !== null}
            value={text}
            spellCheck={false}
            autoComplete="off"
            onChange={(e) => setText(e.target.value)}
            onKeyDown={(e) => {
              if (e.key === "Enter" && (e.metaKey || e.ctrlKey)) {
                e.preventDefault();
                void save();
              }
            }}
          />
          <p className={"doc-problem" + (problem && changed ? " on" : "")} aria-live="polite">
            {problem && changed ? problem : " "}
          </p>
          <p className="field-note">{note}</p>
          {error && (
            <div className="banner error" role="alert">
              {error}
            </div>
          )}
        </div>
        <div className="dialog-foot">
          <Button type="button" disabled={busy} onClick={onClose}>
            Cancel
          </Button>
          <Button type="button" variant="primary" disabled={busy || problem !== null || !changed} onClick={() => void save()}>
            {busy ? "Saving…" : submitLabel}
          </Button>
        </div>
      </div>
    </div>
  );
}
