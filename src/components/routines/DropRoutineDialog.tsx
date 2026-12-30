import { useRef, useState, type FormEvent } from "react";
import { Button } from "@/components/common/ui";
import { SqlPreview } from "@/components/console/SqlPreview";
import { Dialog } from "@/components/dialogs/Dialog";
import { api, errorMessage, type RoutineKind } from "@/lib/api";
import { quoteIdent } from "@/lib/db/sql";
import type { Conn } from "@/lib/types";

interface Props {
  conn: Conn;
  schema: string;
  routineKind: RoutineKind;
  name: string;
  onClose: () => void;
  onDone: () => void;
}

/** Drops a function or procedure, once its name is typed. */
export function DropRoutineDialog({ conn, schema, routineKind, name, onClose, onDone }: Props) {
  const [typed, setTyped] = useState("");
  const [failure, setFailure] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);
  const running = useRef(false);
  const ready = !busy && typed === name;

  const submit = async (e: FormEvent) => {
    e.preventDefault();
    if (!ready || running.current) return;
    running.current = true;
    setBusy(true);
    setFailure(null);
    try {
      await api.dropRoutine(conn.id, schema, name, routineKind);
      onDone();
    } catch (err) {
      setFailure(errorMessage(err));
    } finally {
      running.current = false;
      setBusy(false);
    }
  };

  return (
    <Dialog title={`Drop ${routineKind} ${name}`} onClose={onClose} busy={busy} className="sm" as="form" onSubmit={(e) => void submit(e)}>
      <div className="sm-body">
        <label className="field">
          Type {name} to confirm
          <input className="mono" value={typed} autoFocus spellCheck={false} autoCapitalize="off" autoCorrect="off" onChange={(e) => setTyped(e.target.value)} />
        </label>
        {failure && (
          <div className="banner error" role="alert">
            {failure}
          </div>
        )}
        <SqlPreview statements={[`DROP ${routineKind.toUpperCase()} ${quoteIdent("mysql", schema)}.${quoteIdent("mysql", name)};`]} />
      </div>
      <div className="dialog-foot">
        <Button type="button" onClick={onClose} disabled={busy}>
          Cancel
        </Button>
        <Button type="submit" variant="danger" disabled={!ready}>
          {`Drop ${routineKind}`}
        </Button>
      </div>
    </Dialog>
  );
}
