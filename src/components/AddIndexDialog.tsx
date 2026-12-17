import { useEffect, useId, useMemo, useState } from "react";
import { api, errorMessage, type AddIndex, type Change } from "../lib/api";
import { INDEX_METHODS, columnsAfter, defaultIndexName } from "../lib/changes";
import { Icon, PATHS } from "./Icon";
import { SqlPreview } from "./SqlPreview";
import type { Conn } from "../lib/types";
import { Button, Select, TextInput } from "./ui";

interface Props {
  conn: Conn;
  schema: string;
  table: string;
  existingColumns: string[];
  pending: Change[];
  onCancel: () => void;
  onAdd: (change: AddIndex) => void;
}

export function AddIndexDialog({ conn, schema, table, existingColumns, pending, onCancel, onAdd }: Props) {
  const driver = conn.config.driver;
  const pg = driver === "postgres";
  const titleId = useId();
  const columns = columnsAfter(existingColumns, pending);
  const [picked, setPicked] = useState<string[]>([]);
  const [name, setName] = useState("");
  const [nameEdited, setNameEdited] = useState(false);
  const [method, setMethod] = useState("btree");
  const [desc, setDesc] = useState(false);
  const [nulls, setNulls] = useState<"last" | "first">("last");
  const [partial, setPartial] = useState("");
  const [unique, setUnique] = useState(false);
  const [concurrently, setConcurrently] = useState(false);
  const [ifNotExists, setIfNotExists] = useState(false);
  const [sql, setSql] = useState<string[]>([]);
  const [problem, setProblem] = useState<string | null>(null);

  // The name follows the picked columns until it is typed over.
  const shownName = nameEdited ? name : defaultIndexName(table, picked);

  const change: AddIndex = useMemo(
    () => ({
      kind: "add_index",
      name: shownName.trim(),
      columns: picked,
      method,
      unique,
      descending: desc,
      nulls_first: pg ? nulls === "first" : null,
      partial: partial.trim() || null,
      concurrently,
      if_not_exists: ifNotExists,
    }),
    [shownName, picked, method, unique, desc, pg, nulls, partial, concurrently, ifNotExists],
  );

  useEffect(() => {
    if (picked.length === 0) {
      setSql([]);
      setProblem(null);
      return;
    }
    let current = true;
    const t = setTimeout(() => {
      api
        .previewChanges(conn.id, schema, table, [...pending, change])
        .then((p) => {
          if (!current) return;
          setSql(p.filter((s) => s.change === pending.length).map((s) => s.sql + ";"));
          setProblem(null);
        })
        .catch((e) => {
          if (!current) return;
          setSql([]);
          setProblem(errorMessage(e).replace(/^Change \d+: /, ""));
        });
    }, 200);
    return () => {
      current = false;
      clearTimeout(t);
    };
  }, [conn.id, schema, table, pending, change, picked.length]);

  useEffect(() => {
    const onKey = (e: KeyboardEvent) => e.key === "Escape" && onCancel();
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, [onCancel]);

  const ready = picked.length > 0 && !!change.name && !problem && sql.length > 0;
  const toggle = (c: string) => setPicked((p) => (p.includes(c) ? p.filter((x) => x !== c) : [...p, c]));

  return (
    <div className="overlay" onMouseDown={(e) => e.target === e.currentTarget && onCancel()}>
      <form
        className="dialog sm"
        role="dialog"
        aria-modal="true"
        aria-labelledby={titleId}
        onSubmit={(e) => {
          e.preventDefault();
          if (ready) onAdd(change);
        }}
      >
        <div className="dialog-head">
          <h1 id={titleId}>Add index to {driver === "sqlite" ? table : `${schema}.${table}`}</h1>
          <button type="button" className="icon-btn" aria-label="Close" onClick={onCancel}>
            <Icon d={PATHS.close} size={16} />
          </button>
        </div>
        <div className="sm-body">
          <div className="field-grid two">
            <label className="field">
              Name
              <TextInput
                type="text"
                className="mono"
                value={shownName}
                onChange={(e) => {
                  setName(e.target.value);
                  setNameEdited(true);
                }}
              />
            </label>
            <label className="field">
              Method
              <Select value={method} onChange={(e) => setMethod(e.target.value)} disabled={INDEX_METHODS[driver].length < 2}>
                {INDEX_METHODS[driver].map((m) => (
                  <option key={m}>{m}</option>
                ))}
              </Select>
            </label>
          </div>
          <fieldset className="cols-pick">
            <legend>Columns, in index order: {picked.length ? picked.join(", ") : "pick at least one"}</legend>
            <div className="field-grid two tight">
              {columns.map((c) => (
                <label key={c} className="check">
                  <input type="checkbox" checked={picked.includes(c)} onChange={() => toggle(c)} />
                  <span className="mono">{c}</span>
                </label>
              ))}
            </div>
          </fieldset>
          <div className="field-grid two">
            <label className="field">
              Sort order
              <Select value={desc ? "desc" : "asc"} onChange={(e) => setDesc(e.target.value === "desc")}>
                <option value="asc">Ascending</option>
                <option value="desc">Descending</option>
              </Select>
            </label>
            <label className="field">
              Nulls
              <Select value={nulls} onChange={(e) => setNulls(e.target.value as "last" | "first")} disabled={!pg} title={pg ? undefined : "Only PostgreSQL orders nulls in an index"}>
                <option value="last">Last</option>
                <option value="first">First</option>
              </Select>
            </label>
          </div>
          <label className="field">
            Partial index condition
            <TextInput
              type="text"
              className="mono"
              value={partial}
              onChange={(e) => setPartial(e.target.value)}
              placeholder="plan <> 'free' (optional)"
              disabled={driver === "mysql"}
              title={driver === "mysql" ? "MySQL does not support partial indexes" : undefined}
            />
          </label>
          <div className="check-row">
            <label className="check">
              <input type="checkbox" checked={unique} onChange={(e) => setUnique(e.target.checked)} />
              Unique
            </label>
            <label className="check" title={pg ? "Cannot run inside a transaction" : "Only PostgreSQL builds indexes concurrently"}>
              <input type="checkbox" checked={concurrently} disabled={!pg} onChange={(e) => setConcurrently(e.target.checked)} />
              Create concurrently
            </label>
            <label className="check" title={driver === "mysql" ? "MySQL has no IF NOT EXISTS for indexes" : undefined}>
              <input type="checkbox" checked={ifNotExists} disabled={driver === "mysql"} onChange={(e) => setIfNotExists(e.target.checked)} />
              If not exists
            </label>
          </div>
          <SqlPreview statements={sql} problem={problem} empty="Pick a column to see the SQL." />
        </div>
        <div className="dialog-foot">
          <Button type="button" onClick={onCancel}>
            Cancel
          </Button>
          <Button type="submit" variant="primary" disabled={!ready}>
            Add to pending changes
          </Button>
        </div>
      </form>
    </div>
  );
}
