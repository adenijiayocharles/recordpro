import { useEffect, useMemo, useState } from "react";
import { Dialog } from "@/components/dialogs/Dialog";
import { TypePicker } from "@/components/dialogs/TypePicker";
import { SqlPreview } from "@/components/console/SqlPreview";
import { Button, TextInput } from "@/components/common/ui";
import { api, errorMessage, type NewTable } from "@/lib/api";
import type { Conn } from "@/lib/types";

interface Props {
  conn: Conn;
  schema: string;
  onClose: () => void;
  /** Called with the new table's name once it exists. */
  onCreated: (table: string) => void;
}

interface Col {
  id: number;
  name: string;
  type: string;
  typeProblem: string | null;
  def: string;
  notNull: boolean;
  primary: boolean;
  unique: boolean;
  auto: boolean;
  comment: string;
}

let next = 1;
const blank = (): Col => ({ id: next++, name: "", type: "", typeProblem: null, def: "", notNull: false, primary: false, unique: false, auto: false, comment: "" });

/** Design a new table: its columns, keys and defaults. The SQL shown is the backend's own. */
export function NewTableDialog({ conn, schema, onClose, onCreated }: Props) {
  const driver = conn.config.driver;
  const [name, setName] = useState("");
  const [comment, setComment] = useState("");
  const [cols, setCols] = useState<Col[]>(() => [blank()]);
  const [custom, setCustom] = useState<string[]>([]);
  const [sql, setSql] = useState<string[]>([]);
  const [problem, setProblem] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);
  const [failure, setFailure] = useState<string | null>(null);

  useEffect(() => {
    let current = true;
    api.listColumnTypes(conn.id).then((t) => current && setCustom(t)).catch(() => undefined);
    return () => {
      current = false;
    };
  }, [conn.id]);

  const change = (id: number, patch: Partial<Col>) => setCols((cs) => cs.map((c) => (c.id === id ? { ...c, ...patch } : c)));
  const table: NewTable = useMemo(
    () => ({
      name: name.trim(),
      comment: comment || null,
      columns: cols.map((c) => ({
        name: c.name.trim(),
        data_type: c.type.trim(),
        default: c.def.trim() || null,
        not_null: c.notNull,
        primary_key: c.primary,
        unique: c.unique,
        auto_increment: c.auto,
        comment: c.comment || null,
      })),
    }),
    [name, comment, cols],
  );
  const incomplete = !table.name || cols.some((c) => !c.name.trim() || !c.type || c.typeProblem);

  // The backend checks every name and writes the statements; nothing is built here.
  useEffect(() => {
    if (incomplete) {
      setSql([]);
      setProblem(null);
      return;
    }
    let current = true;
    const t = setTimeout(() => {
      api
        .previewNewTable(conn.id, schema, table)
        .then((p) => {
          if (!current) return;
          setSql(p.map((s) => s.sql + ";"));
          setProblem(null);
        })
        .catch((e) => {
          if (!current) return;
          setSql([]);
          setProblem(errorMessage(e));
        });
    }, 250);
    return () => {
      current = false;
      clearTimeout(t);
    };
  }, [conn.id, schema, table, incomplete]);

  const create = async () => {
    setBusy(true);
    setFailure(null);
    try {
      const r = await api.createTable(conn.id, schema, table);
      if (r.committed) onCreated(table.name);
      else setFailure(r.statements.find((s) => s.error)?.error ?? "The table was not created");
    } catch (e) {
      setFailure(errorMessage(e));
    } finally {
      setBusy(false);
    }
  };

  const ready = !incomplete && !problem && sql.length > 0 && !busy;
  const mysql = driver === "mysql";
  const sqlite = driver === "sqlite";

  return (
    <Dialog
      title={<>New table in {sqlite ? conn.config.name : schema}</>}
      onClose={onClose}
      busy={busy}
      className="sm wide"
      as="form"
      onSubmit={(e) => {
        e.preventDefault();
        if (ready) void create();
      }}
    >
      <div className="sm-body">
        <div className="field-grid two">
          <label className="field">
            Table name
            <TextInput type="text" className="mono" autoFocus value={name} onChange={(e) => setName(e.target.value)} placeholder="orders" />
          </label>
          <label className="field">
            Comment
            <TextInput type="text" value={comment} onChange={(e) => setComment(e.target.value)} placeholder="Optional" disabled={sqlite} title={sqlite ? "SQLite has no table comments" : undefined} />
          </label>
        </div>

        {cols.map((c, i) => (
          <fieldset key={c.id} className="nt-col">
            <legend>Column {i + 1}</legend>
            <div className="nt-head">
              <label className="field grow">
                Name
                <TextInput type="text" className="mono" value={c.name} onChange={(e) => change(c.id, { name: e.target.value })} placeholder={i === 0 ? "id" : "name"} aria-label={`Column ${i + 1} name`} />
              </label>
              <Button type="button" onClick={() => setCols((cs) => cs.filter((x) => x.id !== c.id))} disabled={cols.length === 1} aria-label={`Remove column ${i + 1}`}>
                Remove
              </Button>
            </div>
            <TypePicker
              driver={driver}
              custom={custom}
              onChange={(type, typeProblem) => setCols((cs) => cs.map((x) => (x.id === c.id && (x.type !== type || x.typeProblem !== typeProblem) ? { ...x, type, typeProblem } : x)))}
            />
            <div className="field-grid two">
              <label className="field">
                Default value
                <TextInput type="text" className="mono" value={c.def} onChange={(e) => change(c.id, { def: e.target.value })} placeholder="none" disabled={c.auto} />
              </label>
              <label className="field">
                Comment
                <TextInput type="text" value={c.comment} onChange={(e) => change(c.id, { comment: e.target.value })} placeholder="Optional" disabled={sqlite} title={sqlite ? "SQLite has no column comments" : undefined} />
              </label>
            </div>
            <div className="set-checks">
              <label className="check">
                <input type="checkbox" checked={c.primary} onChange={(e) => change(c.id, { primary: e.target.checked })} />
                Primary key
              </label>
              <label className="check">
                <input type="checkbox" checked={c.notNull || c.primary} disabled={c.primary} onChange={(e) => change(c.id, { notNull: e.target.checked })} />
                Not null
              </label>
              <label className="check">
                <input type="checkbox" checked={c.unique && !c.primary} disabled={c.primary} onChange={(e) => change(c.id, { unique: e.target.checked })} />
                Unique
              </label>
              {mysql && (
                <label className="check">
                  <input type="checkbox" checked={c.auto} onChange={(e) => change(c.id, { auto: e.target.checked, def: e.target.checked ? "" : c.def })} />
                  Auto increment
                </label>
              )}
            </div>
          </fieldset>
        ))}
        <div>
          <Button type="button" onClick={() => setCols((cs) => [...cs, blank()])} disabled={cols.length >= 500}>
            Add column
          </Button>
        </div>
        {failure && (
          <div className="banner error" role="alert">
            {failure}
          </div>
        )}
        <SqlPreview statements={sql} problem={problem} empty="Name the table and its columns to see the SQL." />
      </div>
      <div className="dialog-foot">
        <Button type="button" onClick={onClose} disabled={busy}>
          Cancel
        </Button>
        <Button type="submit" variant="primary" disabled={!ready}>
          {busy ? "Creating…" : "Create table"}
        </Button>
      </div>
    </Dialog>
  );
}
