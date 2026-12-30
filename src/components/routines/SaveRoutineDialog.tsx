import { useState } from "react";
import { Button } from "@/components/common/ui";
import { SqlPreview } from "@/components/console/SqlPreview";
import { Dialog } from "@/components/dialogs/Dialog";
import type { RoutineSavePlan } from "@/lib/api";

interface Props {
  plan: RoutineSavePlan;
  busy: boolean;
  onSave: (acceptGrantLoss: boolean) => void;
  onClose: () => void;
}

/** What saving a routine will run, before it runs. */
export function SaveRoutineDialog({ plan, busy, onSave, onClose }: Props) {
  const [accepted, setAccepted] = useState(false);
  // MySQL has no way to replace one in place.
  const drops = plan.statements.length > 1;
  return (
    <Dialog title="Save routine" onClose={onClose} busy={busy} className="review">
      <div className="sm-body">
        {drops && (
          <div className="field-note">
            The new code is tried under another name first. Then the routine is dropped and created again, so a call made in that moment fails. If creating it fails, the old code is put back.
          </div>
        )}
        {plan.grants.length > 0 && <div className="field-note">Permissions on this routine are granted again afterwards.</div>}
        <SqlPreview statements={[...plan.statements, ...plan.grants]} />
        {plan.grants_unknown && (
          <label className="check">
            <input type="checkbox" checked={accepted} onChange={(e) => setAccepted(e.target.checked)} />
            I cannot see the permissions granted on this routine, and they may be removed
          </label>
        )}
      </div>
      <div className="dialog-foot">
        <Button onClick={onClose} disabled={busy}>
          Cancel
        </Button>
        <Button variant="primary" disabled={busy || (plan.grants_unknown && !accepted)} onClick={() => onSave(accepted)}>
          Save routine
        </Button>
      </div>
    </Dialog>
  );
}
