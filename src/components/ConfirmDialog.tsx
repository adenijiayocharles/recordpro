import { useEffect, useId, useRef } from "react";
import { Button } from "./ui";
import { useEscape } from "../lib/useEscape";

interface Props {
  title: string;
  message: string;
  confirmLabel: string;
  onConfirm: () => void;
  onCancel: () => void;
}

/** A small in-page confirmation, used instead of the browser's own dialogs. */
export function ConfirmDialog({ title, message, confirmLabel, onConfirm, onCancel }: Props) {
  const id = useId();
  const cancelRef = useRef<HTMLButtonElement>(null);
  useEffect(() => {
    cancelRef.current?.focus();
  }, []);
  useEscape(onCancel);
  return (
    <div className="overlay" onMouseDown={(e) => e.target === e.currentTarget && onCancel()}>
      <div className="dialog confirm-dialog" role="alertdialog" aria-modal="true" aria-labelledby={id}>
        <div className="dialog-head">
          <h1 id={id}>{title}</h1>
        </div>
        <p className="confirm-text">{message}</p>
        <div className="dialog-foot">
          <Button ref={cancelRef} type="button" onClick={onCancel}>
            Cancel
          </Button>
          <Button type="button" variant="danger" onClick={onConfirm}>
            {confirmLabel}
          </Button>
        </div>
      </div>
    </div>
  );
}
