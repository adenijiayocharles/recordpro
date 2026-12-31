import { useState, type FormEvent } from "react";
import { Button } from "@/components/common/ui";
import { Dialog } from "@/components/dialogs/Dialog";
import type { RoutineParameter } from "@/lib/api";

interface Props {
  name: string;
  /** The `IN` and `INOUT` parameters, in order. */
  parameters: RoutineParameter[];
  /** One value for each, null for NULL. */
  onRun: (args: (string | null)[]) => void;
  onClose: () => void;
}

/** Asks for the values a routine takes. */
export function RunRoutineDialog({ name, parameters, onRun, onClose }: Props) {
  const [values, setValues] = useState(() => parameters.map(() => ({ text: "", isNull: false })));
  const change = (i: number, next: Partial<(typeof values)[number]>) => setValues((v) => v.map((old, j) => (j === i ? { ...old, ...next } : old)));

  const submit = (e: FormEvent) => {
    e.preventDefault();
    onRun(values.map((v) => (v.isNull ? null : v.text)));
  };

  return (
    <Dialog title={`Run ${name}`} onClose={onClose} className="sm" as="form" onSubmit={submit}>
      <div className="sm-body">
        {parameters.map((p, i) => (
          <div className="routine-param" key={i}>
            <label className="field">
              {p.name} {p.type_label}
              <input className="mono" value={values[i].text} disabled={values[i].isNull} autoFocus={i === 0} spellCheck={false} autoCapitalize="off" autoCorrect="off" onChange={(e) => change(i, { text: e.target.value })} />
            </label>
            <label className="check">
              <input type="checkbox" aria-label={`${p.name} is NULL`} checked={values[i].isNull} onChange={(e) => change(i, { isNull: e.target.checked })} />
              NULL
            </label>
          </div>
        ))}
      </div>
      <div className="dialog-foot">
        <Button onClick={onClose}>Cancel</Button>
        <Button type="submit" variant="primary">
          Run routine
        </Button>
      </div>
    </Dialog>
  );
}
