import { useEffect, useRef, useState, type FormEvent } from "react";
import { Button } from "@/components/common/ui";
import { SqlPreview } from "@/components/console/SqlPreview";
import { Dialog } from "@/components/dialogs/Dialog";
import { api, errorMessage } from "@/lib/api";
import { formatCount } from "@/lib/grid/format";
import type { SchemaInfo } from "@/lib/api";
import type { Conn } from "@/lib/types";

interface Props {
  conn: Conn;
  schema: SchemaInfo;
  onClose: () => void;
  onDone: () => void;
}

const plural = (n: number, word: string) => `${formatCount(n)} ${word}${n === 1 ? "" : "s"}`;

/** Drops a PostgreSQL schema or a MySQL database, once its name is typed. */
export function DropSchemaDialog({ conn, schema, onClose, onDone }: Props) {
  const mysql = conn.config.driver === "mysql";
  const noun = mysql ? "database" : "schema";
  const [typed, setTyped] = useState("");
  const [cascade, setCascade] = useState(false);
  const [sql, setSql] = useState<string[]>([]);
  const [problem, setProblem] = useState<string | null>(null);
  const [failure, setFailure] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);
  const running = useRef(false);

  const views = schema.tables.filter((t) => t.kind === "view").length;

  useEffect(() => {
    setSql([]);
    setProblem(null);
    let current = true;
    api
      .previewDropSchema(conn.id, schema.name, cascade)
      .then((p) => current && setSql(p.map((s) => s.sql + ";")))
      .catch((e) => current && setProblem(errorMessage(e)));
    return () => {
      current = false;
    };
  }, [conn.id, schema.name, cascade]);

  const ready = !busy && typed === schema.name && sql.length > 0 && !problem;

  const submit = async (e: FormEvent) => {
    e.preventDefault();
    if (!ready || running.current) return;
    running.current = true;
    setBusy(true);
    setFailure(null);
    try {
      const report = await api.dropSchema(conn.id, schema.name, cascade);
      if (report.committed) onDone();
      else setFailure(report.statements.find((s) => s.error)?.error ?? `The ${noun} was not dropped`);
    } catch (err) {
      setFailure(errorMessage(err));
    } finally {
      running.current = false;
      setBusy(false);
    }
  };

  return (
    <Dialog title={`Drop ${noun} ${schema.name}`} onClose={onClose} busy={busy} className="sm" as="form" onSubmit={(e) => void submit(e)}>
      <div className="sm-body">
        <div className="field-note">
          It holds {plural(schema.tables.length - views, "table")} and {plural(views, "view")}.
        </div>
        <label className="field">
          Type {schema.name} to confirm
          <input className="mono" value={typed} autoFocus spellCheck={false} autoCapitalize="off" autoCorrect="off" onChange={(e) => setTyped(e.target.value)} />
        </label>
        {!mysql && (
          <label className="check">
            <input type="checkbox" checked={cascade} onChange={(e) => setCascade(e.target.checked)} />
            Also drop everything in it
          </label>
        )}
        {mysql && (
          <div className="banner warn" role="alert">
            This deletes the database and everything in it, including its data.
          </div>
        )}
        {cascade && (
          <div className="banner warn" role="alert">
            This deletes everything in the schema, and can remove views and foreign keys in other schemas that depend on it.
          </div>
        )}
        {failure && (
          <div className="banner error" role="alert">
            {failure}
          </div>
        )}
        <SqlPreview statements={sql} problem={problem} empty="" />
      </div>
      <div className="dialog-foot">
        <Button type="button" onClick={onClose} disabled={busy}>
          Cancel
        </Button>
        <Button type="submit" variant="danger" disabled={!ready}>
          {`Drop ${noun}`}
        </Button>
      </div>
    </Dialog>
  );
}
