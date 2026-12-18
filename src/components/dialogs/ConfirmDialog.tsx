import { useEffect, useRef } from "react";
import { Dialog } from "@/components/dialogs/Dialog";
import { Button } from "@/components/common/ui";

interface Props {
  title: string;
  message: string;
  confirmLabel: string;
  onConfirm: () => void;
  onCancel: () => void;
}

/** A small in-page confirmation, used instead of the browser's own dialogs. */
export function ConfirmDialog({ title, message, confirmLabel, onConfirm, onCancel }: Props) {
  const cancelRef = useRef<HTMLButtonElement>(null);
  useEffect(() => {
    cancelRef.current?.focus();
  }, []);
  return (
    <Dialog
      title={title}
      onClose={onCancel}
      closeButton={false}
      className="confirm-dialog"
      role="alertdialog"
    >
        <p className="confirm-text">{message}</p>
        <div className="dialog-foot">
          <Button ref={cancelRef} type="button" onClick={onCancel}>
            Cancel
          </Button>
          <Button type="button" variant="danger" onClick={onConfirm}>
            {confirmLabel}
          </Button>
        </div>
    </Dialog>
  );
}
