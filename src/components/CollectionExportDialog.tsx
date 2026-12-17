import { useEffect, useId, useState } from "react";
import { save } from "@tauri-apps/plugin-dialog";
import { api, errorMessage, type Destination, type DocumentFormat, type DocumentQuery, type ExportOptions, type ExportOutcome } from "../lib/api";
import { Icon, PATHS } from "./Icon";
import type { Conn } from "../lib/types";
import { Button, Select, TextInput } from "./ui";

interface Props {
  conn: Conn;
  /** The query on screen: every document it matches is exported, not just the page. */
  query: DocumentQuery;
  onClose: () => void;
}

const FORMATS: { id: DocumentFormat; name: string; note: string; ext: string }[] = [
  { id: "json", name: "JSON", note: "One array, types kept", ext: "json" },
  { id: "json_lines", name: "JSON Lines", note: "One document per line", ext: "jsonl" },
  { id: "csv", name: "CSV", note: "Top-level fields", ext: "csv" },
  { id: "tsv", name: "TSV", note: "Tab separated", ext: "tsv" },
];

const NOTES: Record<DocumentFormat, string> = {
  json: "Documents are written as Extended JSON, so ObjectIds, dates and 64-bit numbers keep their types and mongoimport can read the file.",
  json_lines: "Extended JSON, one document per line, as mongoexport writes it.",
  csv: "One column per top-level field. Nested documents and arrays stay as JSON in one cell, and text that starts with = + - or @ gets a leading ' so a spreadsheet does not run it.",
  tsv: "Like CSV, with tabs between the values.",
};

const fmt = (n: number) => n.toLocaleString("en-US");

/** Writes every document a collection query matches to a file or the clipboard. */
export function CollectionExportDialog({ conn, query, onClose }: Props) {
  const titleId = useId();
  const [format, setFormat] = useState<DocumentFormat>("json");
  const [encoding, setEncoding] = useState<ExportOptions["encoding"]>("utf8");
  const [dest, setDest] = useState<"file" | "clipboard">("file");
  const ext = FORMATS.find((f) => f.id === format)!.ext;
  const [path, setPath] = useState("");
  const [edited, setEdited] = useState(false);
  const [overwrite, setOverwrite] = useState(false);
  const [existing, setExisting] = useState(false);
  const [busy, setBusy] = useState(false);
  const [done, setDone] = useState<ExportOutcome | null>(null);
  const [error, setError] = useState<string | null>(null);

  // The extension follows the format until the path is typed over.
  const shownPath = edited ? path : `~/Downloads/${query.collection}.${ext}`;
  const filtered = [query.filter, query.project].some((t) => t.trim() !== "");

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
        setEdited(true);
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
      const outcome = await api.mongoExport(conn.id, query, format, encoding, to);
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

  return (
    <div className="overlay" onMouseDown={(e) => e.target === e.currentTarget && !busy && onClose()}>
      <div className="dialog export" role="dialog" aria-modal="true" aria-labelledby={titleId}>
        <div className="dialog-head">
          <h1 id={titleId}>Export documents</h1>
          <button type="button" className="icon-btn" aria-label="Close" disabled={busy} onClick={onClose}>
            <Icon d={PATHS.close} size={16} />
          </button>
        </div>
        <div className="export-body">
          <div className="export-formats" role="listbox" aria-label="Format">
            <span className="export-label">Format</span>
            {FORMATS.map((f) => (
              <button key={f.id} type="button" role="option" aria-selected={f.id === format} className={"export-format" + (f.id === format ? " on" : "")} onClick={() => setFormat(f.id)}>
                <b>{f.name}</b>
                <span>{f.note}</span>
              </button>
            ))}
          </div>
          <div className="export-main">
            <p className="export-summary">
              Exporting <b>every document that matches</b> in <code>{query.database}.{query.collection}</code>
              {filtered ? ", using the filter and projection on screen" : ""}. Up to {fmt(100_000)} documents.
            </p>
            <p className="field-note">{NOTES[format]}</p>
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
                      setEdited(true);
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
            {error && (
              <div className="banner error" role="alert">
                {error}
              </div>
            )}
            {done && (
              <div className="banner ok" role="status">
                {done.path ? `Saved ${fmt(done.rows)} documents (${fmt(done.bytes)} bytes) to ${done.path}` : `Copied ${fmt(done.rows)} documents to the clipboard`}
              </div>
            )}
          </div>
        </div>
        <div className="dialog-foot">
          <Button type="button" disabled={busy} onClick={onClose}>
            {done ? "Close" : "Cancel"}
          </Button>
          <Button type="button" variant="primary" disabled={busy || (dest === "file" && existing && !overwrite)} onClick={() => void run()}>
            {busy ? "Exporting…" : "Export"}
          </Button>
        </div>
      </div>
    </div>
  );
}
