import { useEffect, useId, useMemo, useState } from "react";
import { save } from "@tauri-apps/plugin-dialog";
import { api, errorMessage, type Cell, type Destination, type ExportFormat, type ExportOptions, type ExportOutcome } from "../lib/api";
import { Icon, PATHS } from "./Icon";
import type { Conn } from "../lib/types";
import { Button, Select, TextInput } from "./ui";

export type ExportSource =
  | { kind: "table"; schema: string; table: string; columns: string[] }
  | { kind: "rows"; name: string; columns: string[]; rows: Cell[][]; label: string };

interface Props {
  conn: Conn;
  source: ExportSource;
  onClose: () => void;
}

const FORMATS: { id: ExportFormat | "excel"; name: string; note: string; ext: string }[] = [
  { id: "csv", name: "CSV", note: "Comma separated", ext: "csv" },
  { id: "tsv", name: "TSV", note: "Tab separated", ext: "tsv" },
  { id: "json", name: "JSON", note: "Array of objects", ext: "json" },
  { id: "sql_insert", name: "SQL INSERT", note: "One statement per row", ext: "sql" },
  { id: "excel", name: "Excel", note: ".xlsx workbook", ext: "xlsx" },
  { id: "markdown", name: "Markdown", note: "Table for docs", ext: "md" },
];

const PREVIEW_ROWS = 3;
const fmt = (n: number) => n.toLocaleString("en-US");
const fileName = (s: ExportSource) => (s.kind === "table" ? s.table : s.name);

export function ExportDialog({ conn, source, onClose }: Props) {
  const titleId = useId();
  const [format, setFormat] = useState<ExportFormat>("csv");
  const [delimiter, setDelimiter] = useState(",");
  const [quoting, setQuoting] = useState<ExportOptions["quoting"]>("when_needed");
  const [nullText, setNullText] = useState("");
  const [encoding, setEncoding] = useState<ExportOptions["encoding"]>("utf8");
  const [header, setHeader] = useState(true);
  const [dest, setDest] = useState<"file" | "clipboard">("file");
  const ext = FORMATS.find((f) => f.id === format)!.ext;
  const [path, setPath] = useState(`~/Downloads/${fileName(source)}.csv`);
  const [pathEdited, setPathEdited] = useState(false);
  const [overwrite, setOverwrite] = useState(false);
  const [sample, setSample] = useState<{ rows: Cell[][]; total: number } | null>(null);
  const [preview, setPreview] = useState("");
  const [previewError, setPreviewError] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);
  const [done, setDone] = useState<ExportOutcome | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [existing, setExisting] = useState(false);

  // The extension follows the format until the path is typed over.
  const shownPath = pathEdited ? path : `~/Downloads/${fileName(source)}.${ext}`;

  const options: ExportOptions = useMemo(
    () => ({ format, delimiter: format === "tsv" ? "\t" : delimiter, quoting, null_text: nullText, encoding, header }),
    [format, delimiter, quoting, nullText, encoding, header],
  );

  // The first rows, for the preview, and how many there are.
  useEffect(() => {
    let live = true;
    if (source.kind === "rows") {
      setSample({ rows: source.rows.slice(0, PREVIEW_ROWS), total: source.rows.length });
    } else {
      api
        .tablePage(conn.id, source.schema, source.table, null, 0, PREVIEW_ROWS)
        .then((p) => live && setSample({ rows: p.rows, total: p.total }))
        .catch((e) => live && setPreviewError(errorMessage(e)));
    }
    return () => {
      live = false;
    };
  }, [conn.id, source]);

  useEffect(() => {
    if (!sample) return;
    let live = true;
    const name = source.kind === "table" ? (conn.config.driver === "sqlite" ? `"${source.table}"` : `${source.schema}.${source.table}`) : "result";
    api
      .exportPreview(conn.id, name, source.columns, sample.rows, options)
      .then((t) => live && (setPreview(t), setPreviewError(null)))
      .catch((e) => live && (setPreview(""), setPreviewError(errorMessage(e))));
    return () => {
      live = false;
    };
  }, [conn.id, conn.config.driver, source, sample, options]);

  useEffect(() => {
    const onKey = (e: KeyboardEvent) => e.key === "Escape" && !busy && onClose();
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, [onClose, busy]);

  const browse = async () => {
    try {
      const chosen = await save({ defaultPath: shownPath.replace(/^~\//, ""), filters: [{ name: FORMATS.find((f) => f.id === format)!.name, extensions: [ext] }] });
      if (chosen) {
        setPath(chosen);
        setPathEdited(true);
        setOverwrite(true); // the system dialog has already asked about replacing it
        setExisting(false);
      }
    } catch (e) {
      setError(errorMessage(e));
    }
  };

  const run = async () => {
    setBusy(true);
    setError(null);
    const to: Destination = dest === "clipboard" ? { kind: "clipboard" } : { kind: "file", path: shownPath, overwrite };
    try {
      const outcome =
        source.kind === "table"
          ? await api.exportTable(conn.id, source.schema, source.table, options, to)
          : await api.exportRows(conn.id, source.name, source.columns, source.rows, options, to);
      if (outcome.text !== null) await navigator.clipboard.writeText(outcome.text);
      setDone(outcome);
    } catch (e) {
      const m = errorMessage(e);
      setExisting(m.includes("already exists"));
      setError(m);
    } finally {
      setBusy(false);
    }
  };

  const total = sample?.total;
  const delimited = format === "csv" || format === "tsv";
  const rowsLabel = total === undefined ? "…" : `${fmt(total)} ${total === 1 ? "row" : "rows"}`;

  return (
    <div className="overlay" onMouseDown={(e) => e.target === e.currentTarget && !busy && onClose()}>
      <div className="dialog export" role="dialog" aria-modal="true" aria-labelledby={titleId}>
        <div className="dialog-head">
          <h1 id={titleId}>Export data</h1>
          <button type="button" className="icon-btn" aria-label="Close" disabled={busy} onClick={onClose}>
            <Icon d={PATHS.close} size={16} />
          </button>
        </div>
        <div className="export-body">
          <div className="export-formats" role="listbox" aria-label="Format">
            <span className="export-label">Format</span>
            {FORMATS.map((f) => (
              <button
                key={f.id}
                type="button"
                role="option"
                aria-selected={f.id === format}
                disabled={f.id === "excel"}
                title={f.id === "excel" ? "Excel workbooks are not built yet" : undefined}
                className={"export-format" + (f.id === format ? " on" : "")}
                onClick={() => f.id !== "excel" && setFormat(f.id)}
              >
                <b>{f.name}</b>
                <span>{f.note}</span>
              </button>
            ))}
          </div>

          <div className="export-main">
            <p className="export-summary">
              Exporting <b>{rowsLabel} · {source.columns.length} {source.columns.length === 1 ? "column" : "columns"}</b> from <code>{source.kind === "table" ? `${source.table}` : source.label}</code>
            </p>
            <div className="field-grid three">
              {format === "csv" && (
                <label className="field">
                  Delimiter
                  <Select value={delimiter} onChange={(e) => setDelimiter(e.target.value)}>
                    <option value=",">Comma ,</option>
                    <option value=";">Semicolon ;</option>
                    <option value="|">Pipe |</option>
                  </Select>
                </label>
              )}
              {delimited && (
                <label className="field">
                  Quote values
                  <Select value={quoting} onChange={(e) => setQuoting(e.target.value as ExportOptions["quoting"])}>
                    <option value="when_needed">When needed</option>
                    <option value="always">Always</option>
                    <option value="never">Never</option>
                  </Select>
                </label>
              )}
              {(delimited || format === "markdown") && (
                <label className="field">
                  Write NULL as
                  <TextInput type="text" value={nullText} placeholder="(empty)" onChange={(e) => setNullText(e.target.value)} />
                </label>
              )}
            </div>
            <div className="field-grid three">
              <label className="field">
                Encoding
                <Select value={encoding} onChange={(e) => setEncoding(e.target.value as ExportOptions["encoding"])} disabled={dest === "clipboard"}>
                  <option value="utf8">UTF-8</option>
                  <option value="utf8_bom">UTF-8 with BOM</option>
                  <option value="latin1">Latin-1</option>
                </Select>
              </label>
            </div>
            {(delimited || format === "markdown") && (
              <label className="check">
                <input type="checkbox" checked={header} onChange={(e) => setHeader(e.target.checked)} />
                First row is column names
              </label>
            )}

            <div className="export-save">
              <span className="export-label">Save to</span>
              <div className="segmented" role="tablist" aria-label="Destination">
                {(["file", "clipboard"] as const).map((d) => (
                  <button key={d} type="button" role="tab" aria-selected={dest === d} className={"seg" + (dest === d ? " active" : "")} onClick={() => setDest(d)}>
                    {d === "file" ? "File" : "Clipboard"}
                  </button>
                ))}
              </div>
              {dest === "file" && (
                <div className="export-path">
                  <TextInput
                    type="text"
                    className="mono"
                    aria-label="File path"
                    value={shownPath}
                    onChange={(e) => {
                      setPath(e.target.value);
                      setPathEdited(true);
                      setOverwrite(false);
                      setExisting(false);
                    }}
                  />
                  <Button type="button" onClick={() => void browse()}>
                    Browse…
                  </Button>
                </div>
              )}
              {existing && (
                <label className="check">
                  <input type="checkbox" checked={overwrite} onChange={(e) => setOverwrite(e.target.checked)} />
                  Replace the existing file
                </label>
              )}
            </div>

            <div className="export-preview-wrap">
              <span className="export-label">Preview</span>
              {previewError ? (
                <div className="banner error" role="alert">{previewError}</div>
              ) : (
                <pre className="export-preview" aria-label="Preview">
                  {preview}
                  {total !== undefined && total > PREVIEW_ROWS && <span className="dim">… {fmt(total - PREVIEW_ROWS)} more rows</span>}
                </pre>
              )}
            </div>
            {error && (
              <div className="banner error" role="alert">
                {error}
              </div>
            )}
            {done && (
              <div className="banner ok" role="status">
                {done.path ? `Saved ${fmt(done.rows)} rows (${fmt(done.bytes)} bytes) to ${done.path}` : `Copied ${fmt(done.rows)} rows to the clipboard`}
              </div>
            )}
          </div>
        </div>
        <div className="dialog-foot">
          <Button type="button" disabled={busy} onClick={onClose}>
            {done ? "Close" : "Cancel"}
          </Button>
          <Button type="button" variant="primary" disabled={busy || total === undefined || (dest === "file" && existing && !overwrite)} onClick={() => void run()}>
            {busy ? "Exporting…" : `Export ${rowsLabel}`}
          </Button>
        </div>
      </div>
    </div>
  );
}
