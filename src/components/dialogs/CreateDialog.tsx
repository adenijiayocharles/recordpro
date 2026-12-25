import { useEffect, useState, type ReactNode } from "react";
import { Dialog } from "@/components/dialogs/Dialog";
import { SqlPreview } from "@/components/console/SqlPreview";
import { Button } from "@/components/common/ui";
import { errorMessage, type ApplyReport, type Planned } from "@/lib/api";

interface Props {
  title: ReactNode;
  /** What is being made, as in "Create view". */
  noun: string;
  /** Changes whenever the fields do; null while they are incomplete. */
  request: string | null;
  empty: string;
  preview: () => Promise<Planned[]>;
  create: () => Promise<ApplyReport>;
  onClose: () => void;
  onCreated: () => void;
  children: ReactNode;
}

/** The frame for making something new: fields, the backend's own SQL, and Create. */
export function CreateDialog({ title, noun, request, empty, preview, create, onClose, onCreated, children }: Props) {
  const [sql, setSql] = useState<string[]>([]);
  const [problem, setProblem] = useState<string | null>(null);
  const [failure, setFailure] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);

  useEffect(() => {
    setSql([]);
    setProblem(null);
    if (request === null) return;
    let current = true;
    const wait = setTimeout(() => {
      preview()
        .then((p) => current && setSql(p.map((s) => s.sql + ";")))
        .catch((e) => current && setProblem(errorMessage(e)));
    }, 250);
    return () => {
      current = false;
      clearTimeout(wait);
    };
    // `request` stands for the fields `preview` reads.
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [request]);

  const ready = request !== null && sql.length > 0 && !problem && !busy;
  const submit = async () => {
    setBusy(true);
    setFailure(null);
    try {
      const report = await create();
      if (report.committed) onCreated();
      else setFailure(report.statements.find((s) => s.error)?.error ?? `The ${noun} was not created`);
    } catch (e) {
      setFailure(errorMessage(e));
    } finally {
      setBusy(false);
    }
  };

  return (
    <Dialog
      title={title}
      onClose={onClose}
      busy={busy}
      className="sm wide"
      as="form"
      onSubmit={(e) => {
        e.preventDefault();
        if (ready) void submit();
      }}
    >
      <div className="sm-body">
        {children}
        {failure && (
          <div className="banner error" role="alert">
            {failure}
          </div>
        )}
        <SqlPreview statements={sql} problem={problem} empty={empty} />
      </div>
      <div className="dialog-foot">
        <Button type="button" onClick={onClose} disabled={busy}>
          Cancel
        </Button>
        <Button type="submit" variant="primary" disabled={!ready}>
          {busy ? "Creating…" : `Create ${noun}`}
        </Button>
      </div>
    </Dialog>
  );
}
