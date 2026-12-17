import { useEffect, useId, useMemo, useState } from "react";
import { api, errorMessage, type AddColumn, type Change, type ColumnKey, type ColumnPosition } from "../lib/api";
import { FK_ACTIONS, TYPE_SUGGESTIONS, columnsAfter } from "../lib/changes";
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
  onAdd: (change: AddColumn) => void;
}

export function AddColumnDialog({ conn, schema, table, existingColumns, pending, onCancel, onAdd }: Props) {
  const driver = conn.config.driver;
  const titleId = useId();
  const [name, setName] = useState("");
  const [type, setType] = useState(TYPE_SUGGESTIONS[driver][0]);
  const [def, setDef] = useState("");
  // "check" and "fk" are choices of this dialog; they become the check and references fields.
  const [choice, setChoice] = useState<ColumnKey | "check" | "fk">("none");
  const key: ColumnKey = choice === "check" || choice === "fk" ? "none" : choice;
  const [checkExpr, setCheckExpr] = useState("");
  const tables = useMemo(
    () => conn.schema.schemas.flatMap((s) => s.tables.filter((t) => t.kind === "table").map((t) => ({ schema: s.name, name: t.name, columns: t.columns.map((c) => c.name) }))),
    [conn.schema],
  );
  const [target, setTarget] = useState(""); // "schema.table"
  const [targetCol, setTargetCol] = useState("");
  const [onDelete, setOnDelete] = useState("NO ACTION");
  const targetTable = tables.find((t) => `${t.schema}.${t.name}` === target);
  const [after, setAfter] = useState("last"); // "last" | "first" | "after:<column>"
  const [notNull, setNotNull] = useState(false);
  const [comment, setComment] = useState("");
  const [sql, setSql] = useState<string[]>([]);
  const [problem, setProblem] = useState<string | null>(null);

  const position: ColumnPosition = after === "first" ? { at: "first" } : after.startsWith("after:") ? { at: "after", column: after.slice(6) } : { at: "last" };
  const change: AddColumn = useMemo(
    () => ({
      kind: "add_column",
      name: name.trim(),
      data_type: type.trim(),
      default: def.trim() || null,
      not_null: notNull,
      key,
      comment: comment || null,
      position,
      check: choice === "check" ? checkExpr.trim() || null : null,
      references: choice === "fk" && targetTable && targetCol ? { schema: driver === "sqlite" ? null : targetTable.schema, table: targetTable.name, column: targetCol, on_delete: onDelete, on_update: null } : null,
    }),
    // position is derived from `after`
    // eslint-disable-next-line react-hooks/exhaustive-deps
    [name, type, def, notNull, key, comment, after, choice, checkExpr, targetTable, targetCol, onDelete, driver],
  );

  // The preview is the backend's own SQL for exactly this change.
  useEffect(() => {
    if (!change.name) {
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
  }, [conn.id, schema, table, pending, change]);

  useEffect(() => {
    const onKey = (e: KeyboardEvent) => e.key === "Escape" && onCancel();
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, [onCancel]);

  const cols = columnsAfter(existingColumns, pending);
  const incomplete = (choice === "check" && !checkExpr.trim()) || (choice === "fk" && !(targetTable && targetCol));
  const ready = !!change.name && !!change.data_type && !problem && sql.length > 0 && !incomplete;
  const mysql = driver === "mysql";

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
          <h1 id={titleId}>
            Add column to {driver === "sqlite" ? table : `${schema}.${table}`}
          </h1>
          <button type="button" className="icon-btn" aria-label="Close" onClick={onCancel}>
            <Icon d={PATHS.close} size={16} />
          </button>
        </div>
        <div className="sm-body">
          <div className="field-grid two">
            <label className="field">
              Name
              <TextInput type="text" className="mono" autoFocus value={name} onChange={(e) => setName(e.target.value)} placeholder="last_login_at" />
            </label>
            <label className="field">
              Type
              <TextInput type="text" className="mono" list="col-types" value={type} onChange={(e) => setType(e.target.value)} />
              <datalist id="col-types">
                {TYPE_SUGGESTIONS[driver].map((t) => (
                  <option key={t} value={t} />
                ))}
              </datalist>
            </label>
          </div>
          <div className="field-grid two">
            <label className="field">
              Default value
              <TextInput type="text" className="mono" value={def} onChange={(e) => setDef(e.target.value)} placeholder="none" />
            </label>
            <label className="field">
              Key or constraint
              <Select value={choice} onChange={(e) => setChoice(e.target.value as ColumnKey | "check" | "fk")}>
                <option value="none">None</option>
                <option value="primary_key" disabled={driver === "sqlite"}>
                  Primary key
                </option>
                <option value="unique">Unique</option>
                <option value="index">Index</option>
                <option value="check">CHECK…</option>
                <option value="fk">Foreign key…</option>
              </Select>
            </label>
          </div>
          {choice === "check" && (
            <label className="field">
              CHECK expression
              <TextInput type="text" className="mono" value={checkExpr} onChange={(e) => setCheckExpr(e.target.value)} placeholder="price >= 0" />
            </label>
          )}
          {choice === "fk" && (
            <div className="field-grid three">
              <label className="field">
                References table
                <Select
                  value={target}
                  onChange={(e) => {
                    setTarget(e.target.value);
                    setTargetCol("");
                  }}
                >
                  <option value="">Choose…</option>
                  {tables.map((t) => (
                    <option key={`${t.schema}.${t.name}`} value={`${t.schema}.${t.name}`}>
                      {driver === "sqlite" ? t.name : `${t.schema}.${t.name}`}
                    </option>
                  ))}
                </Select>
              </label>
              <label className="field">
                Column
                <Select value={targetCol} onChange={(e) => setTargetCol(e.target.value)} disabled={!targetTable}>
                  <option value="">Choose…</option>
                  {targetTable?.columns.map((c) => (
                    <option key={c}>{c}</option>
                  ))}
                </Select>
              </label>
              <label className="field">
                On delete
                <Select value={onDelete} onChange={(e) => setOnDelete(e.target.value)}>
                  {FK_ACTIONS.map((a) => (
                    <option key={a}>{a}</option>
                  ))}
                </Select>
              </label>
            </div>
          )}
          <div className="field-grid two">
            <label className="field">
              Position
              <Select value={after} onChange={(e) => setAfter(e.target.value)} disabled={!mysql} title={mysql ? undefined : "New columns go at the end in this database"}>
                <option value="last">Last</option>
                {mysql && <option value="first">First</option>}
                {mysql && cols.map((c) => <option key={c} value={`after:${c}`}>After {c}</option>)}
              </Select>
            </label>
            <label className="check pad-top">
              <input type="checkbox" checked={notNull} onChange={(e) => setNotNull(e.target.checked)} />
              Not null
            </label>
          </div>
          <label className="field">
            Comment
            <TextInput type="text" value={comment} onChange={(e) => setComment(e.target.value)} placeholder="Optional" disabled={driver === "sqlite"} title={driver === "sqlite" ? "SQLite has no column comments" : undefined} />
          </label>
          <SqlPreview statements={sql} problem={problem} empty="Name the column to see the SQL." />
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
