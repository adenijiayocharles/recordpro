import { useEffect, useRef, useState, type FormEvent } from "react";
import { Button } from "@/components/common/ui";
import { SqlPreview } from "@/components/console/SqlPreview";
import { Dialog } from "@/components/dialogs/Dialog";
import { api, errorMessage, type TableAction } from "@/lib/api";
import type { Conn } from "@/lib/types";

interface Props {
  conn: Conn;
  schema: string;
  table: string;
  isView: boolean;
  action: "rename" | "truncate" | "drop";
  onClose: () => void;
  onDone: (change: TableAction) => void;
}

const VERB = { rename: "Rename", truncate: "Truncate", drop: "Drop" };
/** Foreign key actions that change the referencing table's rows when rows here go. */
const CHANGES_ROWS = ["CASCADE", "SET NULL", "SET DEFAULT"];

export function TableActionDialog({ conn, schema, table, isView, action, onClose, onDone }: Props) {
  const [name, setName] = useState("");
  const [typed, setTyped] = useState("");
  const [sql, setSql] = useState<string[]>([]);
  const [problem, setProblem] = useState<string | null>(null);
  const [failure, setFailure] = useState<string | null>(null);
  const [affected, setAffected] = useState<string[] | null>(action === "rename" || conn.config.driver !== "sqlite" ? [] : null);
  const [busy, setBusy] = useState(false);
  const running = useRef(false);

  const to = name.trim();
  const change: TableAction | null =
    action === "drop" ? { kind: "drop_table" } : action === "truncate" ? { kind: "truncate_table" } : to && to !== table ? { kind: "rename_table", to } : null;
  const changeKey = JSON.stringify(change);

  // The backend checks the names and writes the statement; it is shown before it runs.
  useEffect(() => {
    const asked = JSON.parse(changeKey) as TableAction | null;
    setSql([]);
    setProblem(null);
    if (!asked) return;
    let current = true;
    // Checking a new name reads the schema, so wait for a pause in typing.
    const wait = setTimeout(
      () =>
        void api
          .previewChanges(conn.id, schema, table, [asked])
          .then((p) => current && setSql(p.map((s) => s.sql + ";")))
          .catch((e) => current && setProblem(errorMessage(e))),
      asked.kind === "rename_table" ? 250 : 0,
    );
    return () => {
      current = false;
      clearTimeout(wait);
    };
  }, [conn.id, schema, table, changeKey]);

  useEffect(() => {
    // PostgreSQL and MySQL refuse to empty or drop a referenced table; only SQLite follows the cascade.
    if (action === "rename" || conn.config.driver !== "sqlite") return;
    let current = true;
    // A row deleted by a cascade can set off more, so follow the chain as far as it goes.
    const read = async () => {
      const at = (s: string, t: string) => `${s}.${t}`;
      const self = at(schema, table);
      const listed = new Map<string, string>();
      const followed = new Set([self]);
      const queue = [{ schema, table }];
      for (let i = 0; i < queue.length && current; i++) {
        const d = await api.tableDetail(conn.id, queue[i].schema, queue[i].table);
        for (const f of d.referenced_by) {
          const rule = f.on_delete.toUpperCase();
          const key = at(f.from_schema, f.from_table);
          if (!CHANGES_ROWS.includes(rule)) continue;
          if (key !== self) listed.set(key, f.from_schema === schema ? f.from_table : key);
          // SET NULL and SET DEFAULT keep the row, so nothing follows from them.
          if (rule === "CASCADE" && !followed.has(key)) {
            followed.add(key);
            queue.push({ schema: f.from_schema, table: f.from_table });
          }
        }
      }
      if (current) setAffected([...listed.values()]);
    };
    read().catch((e) => current && setFailure(errorMessage(e)));
    return () => {
      current = false;
    };
  }, [conn.id, conn.config.driver, schema, table, action]);

  const confirmed = action === "rename" || typed === table;
  // For truncate and drop the foreign keys must have been read, so the warning is never skipped.
  const ready = !busy && !!change && confirmed && sql.length > 0 && !problem && affected !== null;

  const submit = async (e: FormEvent) => {
    e.preventDefault();
    if (!ready || !change || running.current) return;
    running.current = true;
    setBusy(true);
    setFailure(null);
    try {
      const report = await api.applyChanges(conn.id, schema, table, [change], true, true);
      const error = report.statements.find((s) => s.error)?.error;
      if (error) setFailure(error);
      else onDone(change);
    } catch (err) {
      setFailure(errorMessage(err));
    } finally {
      running.current = false;
      setBusy(false);
    }
  };

  const noun = isView ? "view" : "table";
  return (
    <Dialog title={`${VERB[action]} ${noun} ${table}`} onClose={onClose} busy={busy} className="sm" as="form" onSubmit={(e) => void submit(e)}>
      <div className="sm-body">
        {action === "rename" ? (
          <label className="field">
            New name
            <input className="mono" value={name} autoFocus spellCheck={false} autoCapitalize="off" autoCorrect="off" onChange={(e) => setName(e.target.value)} />
          </label>
        ) : (
          <label className="field">
            Type {table} to confirm
            <input className="mono" value={typed} autoFocus spellCheck={false} autoCapitalize="off" autoCorrect="off" onChange={(e) => setTyped(e.target.value)} />
          </label>
        )}
        {affected && affected.length > 0 && (
          <div className="banner warn" role="alert">
            Rows in other tables will be deleted or changed by their foreign keys: {affected.join(", ")}.
          </div>
        )}
        <div className="field-note">Unsaved row edits on this {noun} are discarded.</div>
        {action === "truncate" && conn.config.driver === "sqlite" && (
          <div className="field-note">SQLite deletes the rows rather than truncating: delete triggers run, and AUTOINCREMENT numbering carries on.</div>
        )}
        {failure && (
          <div className="banner error" role="alert">
            {failure}
          </div>
        )}
        <SqlPreview statements={sql} problem={problem} empty={action === "rename" ? "Enter a new name to see the SQL." : ""} />
      </div>
      <div className="dialog-foot">
        <Button type="button" onClick={onClose} disabled={busy}>
          Cancel
        </Button>
        <Button type="submit" variant={action === "rename" ? "primary" : "danger"} disabled={!ready}>
          {`${VERB[action]} ${noun}`}
        </Button>
      </div>
    </Dialog>
  );
}
