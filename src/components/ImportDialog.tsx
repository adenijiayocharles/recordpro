import { useEffect, useId, useMemo, useState } from "react";
import { open } from "@tauri-apps/plugin-dialog";
import { api, errorMessage, type ColumnMapping, type DateFormat, type FileInfo, type ImportSample } from "../lib/api";
import { autoMatch, statusOf, type Row } from "../lib/importMatch";
import { Icon, PATHS } from "./Icon";
import { SqlPreview } from "./SqlPreview";
import type { Conn } from "../lib/types";

interface Props {
  conn: Conn;
  schema: string;
  table: string;
  onClose: () => void;
  /** Rows went in: reload what is showing. */
  onImported: () => void;
}

const fmt = (n: number) => n.toLocaleString("en-US");
const DELIMITERS: { value: string; label: string }[] = [
  { value: "", label: "Detect" },
  { value: ",", label: "Comma ," },
  { value: ";", label: "Semicolon ;" },
  { value: "\\t", label: "Tab" },
  { value: "|", label: "Pipe |" },
];
const DELIMITER_NAME: Record<string, string> = { ",": "comma", ";": "semicolon", "\\t": "tab", "|": "pipe" };

export function ImportDialog({ conn, schema, table: initialTable, onClose, onImported }: Props) {
  const titleId = useId();
  const driver = conn.config.driver;
  const [step, setStep] = useState<1 | 2 | 3>(1);
  const [path, setPath] = useState("");
  const [delimiter, setDelimiter] = useState("");
  const [info, setInfo] = useState<FileInfo | null>(null);
  const [target, setTarget] = useState(initialTable);
  const [rows, setRows] = useState<Row[]>([]);
  const [emptyAsNull, setEmptyAsNull] = useState(true);
  const [oneTx, setOneTx] = useState(true);
  const [sample, setSample] = useState<ImportSample | null>(null);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [imported, setImported] = useState<number | null>(null);

  const tables = useMemo(() => conn.schema.schemas.find((s) => s.name === schema)?.tables.filter((t) => t.kind === "table") ?? [], [conn.schema, schema]);
  const columns = useMemo(() => tables.find((t) => t.name === target)?.columns ?? [], [tables, target]);
  const subject = driver === "sqlite" ? target : `${schema}.${target}`;

  useEffect(() => {
    const onKey = (e: KeyboardEvent) => e.key === "Escape" && !busy && onClose();
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, [onClose, busy]);

  const inspect = async (p: string, d: string, rematch: boolean) => {
    setBusy(true);
    setError(null);
    try {
      const i = await api.importInspect(p, d || null);
      setInfo(i);
      if (rematch) setRows(autoMatch(i, columns));
      return i;
    } catch (e) {
      setError(errorMessage(e));
      return null;
    } finally {
      setBusy(false);
    }
  };

  const browse = async () => {
    try {
      const chosen = await open({ multiple: false, directory: false, filters: [{ name: "CSV", extensions: ["csv", "tsv", "txt"] }] });
      if (typeof chosen === "string") setPath(chosen);
    } catch (e) {
      setError(errorMessage(e));
    }
  };

  const toStep2 = async () => {
    if (await inspect(path, delimiter, true)) setStep(2);
  };

  // Changing the table keeps the file but matches again.
  const changeTarget = (name: string) => {
    setTarget(name);
    const cols = tables.find((t) => t.name === name)?.columns ?? [];
    if (info) setRows(autoMatch(info, cols));
  };

  const mappings: ColumnMapping[] = rows.map((r) => ({ file_index: r.index, column: r.column, clean_number: r.cleanNumber, date_format: r.dateFormat }));
  const options = { empty_as_null: emptyAsNull };
  const matched = rows.filter((r) => r.column !== null).length;
  const duplicate = rows.find((r, i) => r.column !== null && rows.findIndex((o) => o.column === r.column) !== i);

  const toStep3 = async () => {
    setBusy(true);
    setError(null);
    try {
      setSample(await api.importSample(conn.id, schema, target, path, delimiter || null, mappings, options));
      setStep(3);
    } catch (e) {
      setError(errorMessage(e));
    } finally {
      setBusy(false);
    }
  };

  // The sample depends on the options on the last step.
  useEffect(() => {
    if (step !== 3) return;
    let live = true;
    api
      .importSample(conn.id, schema, target, path, delimiter || null, mappings, options)
      .then((s) => live && setSample(s))
      .catch((e) => live && setError(errorMessage(e)));
    return () => {
      live = false;
    };
    // mappings is derived from rows, which do not change on this step
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [emptyAsNull]);

  const run = async () => {
    setBusy(true);
    setError(null);
    try {
      const report = await api.importApply(conn.id, schema, target, path, delimiter || null, mappings, options, oneTx);
      if (report.committed) {
        setImported(report.statements.length);
        onImported();
      } else {
        const failed = report.statements.findIndex((s) => s.error);
        setError(`Row ${failed + 1} failed: ${report.statements[failed]?.error ?? "unknown error"}.${report.rolled_back ? " Nothing was imported." : ` ${failed} rows were imported before it.`}`);
      }
    } catch (e) {
      setError(errorMessage(e));
    } finally {
      setBusy(false);
    }
  };

  const setRow = (i: number, patch: Partial<Row>) => setRows((rs) => rs.map((r, k) => (k === i ? { ...r, ...patch } : r)));
  const clean = (r: Row) => (r.cleanNumber ? "number" : r.dateFormat ?? "none");
  const setClean = (i: number, v: string) => setRow(i, { cleanNumber: v === "number", dateFormat: v === "dmy" || v === "mdy" ? (v as DateFormat) : null });

  const steps = ["Choose file", "Match columns", "Review and import"];
  const total = info?.total_rows ?? 0;

  return (
    <div className="overlay" onMouseDown={(e) => e.target === e.currentTarget && !busy && onClose()}>
      <div className="dialog import" role="dialog" aria-modal="true" aria-labelledby={titleId}>
        <div className="dialog-head">
          <h1 id={titleId}>Import data</h1>
          <button type="button" className="icon-btn" aria-label="Close" disabled={busy} onClick={onClose}>
            <Icon d={PATHS.close} size={16} />
          </button>
        </div>

        <ol className="import-steps" aria-label="Steps">
          {steps.map((s, i) => (
            <li key={s} className={step === i + 1 ? "on" : step > i + 1 ? "done" : ""} aria-current={step === i + 1 ? "step" : undefined}>
              <span>{step > i + 1 ? "✓" : i + 1}</span>
              {s}
            </li>
          ))}
        </ol>

        <div className="import-body">
          {imported !== null ? (
            <div className="banner ok" role="status">
              Imported {fmt(imported)} {imported === 1 ? "row" : "rows"} into {subject}.
            </div>
          ) : step === 1 ? (
            <>
              <label className="field">
                CSV file
                <span className="export-path">
                  <input type="text" className="mono" autoFocus value={path} placeholder="~/Downloads/new_customers.csv" onChange={(e) => setPath(e.target.value)} onKeyDown={(e) => e.key === "Enter" && path.trim() && void toStep2()} />
                  <button type="button" className="btn" onClick={() => void browse()}>
                    Browse…
                  </button>
                </span>
              </label>
              <label className="field narrow-field">
                Import into
                <select value={target} onChange={(e) => setTarget(e.target.value)}>
                  {tables.map((t) => (
                    <option key={t.name} value={t.name}>
                      {driver === "sqlite" ? t.name : `${schema}.${t.name}`}
                    </option>
                  ))}
                </select>
              </label>
              <p className="dim">The first row of the file is read as column names. Files up to 64 MB and 50,000 rows.</p>
            </>
          ) : step === 2 && info ? (
            <>
              <div className="import-file">
                <span className="mono">{path.split(/[\\/]/).pop()}</span>
                <span className="dim">
                  {fmt(total)} rows · {info.encoding} · {DELIMITER_NAME[info.delimiter] ?? info.delimiter}
                </span>
                <div className="grow" />
                <label className="inline-field">
                  Delimiter
                  <select
                    value={delimiter}
                    onChange={(e) => {
                      setDelimiter(e.target.value);
                      void inspect(path, e.target.value, true);
                    }}
                  >
                    {DELIMITERS.map((d) => (
                      <option key={d.value} value={d.value}>
                        {d.label}
                      </option>
                    ))}
                  </select>
                </label>
                <label className="inline-field">
                  Import into
                  <select value={target} onChange={(e) => changeTarget(e.target.value)}>
                    {tables.map((t) => (
                      <option key={t.name} value={t.name}>
                        {driver === "sqlite" ? t.name : `${schema}.${t.name}`}
                      </option>
                    ))}
                  </select>
                </label>
              </div>
              <table className="t import-map">
                <thead>
                  <tr>
                    <th scope="col">File column</th>
                    <th scope="col">First value</th>
                    <th scope="col" aria-hidden="true" />
                    <th scope="col">Table column</th>
                    <th scope="col">Type</th>
                    <th scope="col">Clean-up</th>
                    <th scope="col">Status</th>
                  </tr>
                </thead>
                <tbody>
                  {rows.map((r, i) => {
                    const st = statusOf(r, columns);
                    const type = columns.find((c) => c.name === r.column)?.data_type;
                    return (
                      <tr key={r.index} className={r.column === null ? "skipped" : ""}>
                        <th scope="row">{r.header || `(column ${r.index + 1})`}</th>
                        <td className="mono dim">{info.sample[0]?.[r.index] ?? ""}</td>
                        <td aria-hidden="true">→</td>
                        <td>
                          <select aria-label={`Table column for ${r.header}`} value={r.column ?? ""} onChange={(e) => setRow(i, { column: e.target.value || null, cleanNumber: false, dateFormat: null })}>
                            <option value="">Skip this column</option>
                            {columns.map((c) => (
                              <option key={c.name} value={c.name}>
                                {c.name}
                              </option>
                            ))}
                          </select>
                        </td>
                        <td className="mono dim">{type ?? ""}</td>
                        <td>
                          <select aria-label={`Clean-up for ${r.header}`} value={clean(r)} disabled={r.column === null} onChange={(e) => setClean(i, e.target.value)}>
                            <option value="none">None</option>
                            <option value="number">Strip £ $ € and separators</option>
                            <option value="dmy">Date DD/MM/YYYY</option>
                            <option value="mdy">Date MM/DD/YYYY</option>
                          </select>
                        </td>
                        <td>
                          <span className={"import-status " + st.tone}>{st.text}</span>
                        </td>
                      </tr>
                    );
                  })}
                </tbody>
              </table>
              {duplicate && <div className="banner error" role="alert">Two file columns go to {duplicate.column}. Match each table column once.</div>}
            </>
          ) : step === 3 && sample ? (
            <>
              <p className="export-summary">
                Importing <b>{fmt(sample.rows)} {sample.rows === 1 ? "row" : "rows"}</b> into <code>{subject}</code> from <code>{path.split(/[\\/]/).pop()}</code>
              </p>
              {sample.problems.length > 0 && (
                <div className="alert-red" role="alert">
                  <div>
                    <b>Some rows cannot be imported</b>
                    {sample.problems.map((p) => (
                      <span key={p}>{p}</span>
                    ))}
                    <span>Go back and change the clean-up, or fix the file. Nothing is imported while rows have problems.</span>
                  </div>
                </div>
              )}
              <div>
                <span className="export-label">First {sample.statements.length} statements</span>
                <SqlPreview statements={sample.statements.map((s) => s.sql + ";")} />
              </div>
              <div className="check-row">
                <label className="check">
                  <input type="checkbox" checked={emptyAsNull} onChange={(e) => setEmptyAsNull(e.target.checked)} />
                  Empty cells become NULL
                </label>
                <label className="check" title="If any row fails, none are imported">
                  <input type="checkbox" checked={oneTx} onChange={(e) => setOneTx(e.target.checked)} />
                  Run as one transaction
                </label>
              </div>
              {!oneTx && <p className="dim review-note">Without a transaction, rows before a failure stay imported.</p>}
            </>
          ) : null}
          {error && (
            <div className="banner error" role="alert">
              {error}
            </div>
          )}
        </div>

        <div className="dialog-foot import-foot">
          <span className="dim">{step === 2 ? `${matched} of ${rows.length} columns matched` : ""}</span>
          <div className="grow" />
          {imported !== null ? (
            <button type="button" className="btn primary" onClick={onClose}>
              Close
            </button>
          ) : (
            <>
              {step > 1 && (
                <button type="button" className="btn" disabled={busy} onClick={() => setStep((s) => (s - 1) as 1 | 2)}>
                  Back
                </button>
              )}
              {step === 1 && (
                <button type="button" className="btn primary" disabled={busy || !path.trim()} onClick={() => void toStep2()}>
                  {busy ? "Reading…" : "Next: match columns"}
                </button>
              )}
              {step === 2 && (
                <button type="button" className="btn primary" disabled={busy || matched === 0 || !!duplicate} onClick={() => void toStep3()}>
                  Next: review
                </button>
              )}
              {step === 3 && (
                <button type="button" className="btn primary" disabled={busy || !sample || sample.problems.length > 0 || sample.rows === 0} onClick={() => void run()}>
                  {busy ? "Importing…" : `Import ${fmt(sample?.rows ?? 0)} ${sample?.rows === 1 ? "row" : "rows"}`}
                </button>
              )}
            </>
          )}
        </div>
      </div>
    </div>
  );
}
