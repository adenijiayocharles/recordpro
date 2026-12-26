import { useState } from "react";
import { save } from "@tauri-apps/plugin-dialog";
import { Dialog } from "@/components/dialogs/Dialog";
import { Button } from "@/components/common/ui";
import { api, errorMessage, type ExportContents, type ExportEngine, type ExportKind, type ExportProgress } from "@/lib/api";
import { enabledKinds, formatBytes, initialKinds, KIND_LABELS, missingNeeds } from "@/lib/db/exportChoices";
import { useLoad } from "@/lib/hooks/useLoad";
import { useSettled } from "@/lib/hooks/useSettled";
import type { Conn } from "@/lib/types";

const CONTENTS: [ExportContents, string][] = [
  ["structure_and_data", "Structure and data"],
  ["structure", "Structure only"],
  ["data", "Data only"],
];

/** One schema written to a `.sql` file: what goes in is chosen here. */
export function ExportSchemaDialog({ conn, schema, onClose }: { conn: Conn; schema: string; onClose: () => void }) {
  const { data: info, error } = useLoad(() => api.schemaExportInfo(conn.id, schema), `${conn.id}|${schema}`);
  const [contents, setContents] = useState<ExportContents>("structure_and_data");
  const [picked, setPicked] = useState<Set<ExportKind> | null>(null);
  const [job, setJob] = useState<string | null>(null);
  const [progress, setProgress] = useState<ExportProgress | null>(null);
  const [result, setResult] = useState<{ saved: boolean; text: string } | null>(null);
  const name = conn.config.driver === "sqlite" ? conn.config.name : schema;

  const ticked = picked ?? (info ? initialKinds(info) : new Set<ExportKind>());
  const enabled = info ? enabledKinds(info, contents) : new Set<ExportKind>();
  const chosen = new Set([...ticked].filter((kind) => enabled.has(kind)));
  const tool = info?.tool;
  // mysqldump writes no GRANT, so it cannot do what that tick asks for.
  const unusable = tool?.state === "unavailable" ? tool.reason : conn.config.driver === "mysql" && chosen.has("grants") ? "mysqldump does not write grants" : null;
  const usable = tool?.state === "ready" && unusable === null ? tool.label : null;
  const [preferred, setPreferred] = useState<ExportEngine>("tool");
  const engine: ExportEngine = usable === null ? "built_in" : preferred;
  const notIncluded = (engine === "tool" ? info?.tool_not_included : info?.not_included) ?? [];
  const request = { schema, contents, kinds: [...chosen], engine };
  /** Where a tool failed to write, for trying again with the built-in exporter. */
  const [failed, setFailed] = useState<string | null>(null);
  const busy = job !== null;
  const ready = chosen.size > 0;

  // Only the structure is short enough to be worth reading first.
  const previewing = contents === "structure" && ready;
  // Each preview reads the whole schema again, so it waits for the ticks to settle.
  const wanted = `${conn.id}|${schema}|${previewing}|${request.kinds.join(",")}`;
  const settled = useSettled(wanted, 300);
  const preview = useLoad(() => (previewing && settled === wanted ? api.schemaPreview(conn.id, request) : Promise.resolve("")), settled);

  const toggle = (kind: ExportKind) => {
    const next = new Set(ticked);
    if (!next.delete(kind)) next.add(kind);
    setPicked(next);
  };

  const write = async (path: string, using: ExportEngine) => {
    const id = crypto.randomUUID();
    setResult(null);
    setFailed(null);
    setProgress(null);
    setJob(id);
    try {
      // The system dialog has already asked about replacing a file.
      const report = await api.schemaExport(conn.id, id, { ...request, engine: using }, path, true, setProgress);
      setResult({ saved: true, text: `Saved to ${report.path} (${formatBytes(report.bytes)}, ${report.exporter})` });
    } catch (e) {
      const text = errorMessage(e);
      setResult({ saved: false, text });
      if (using === "tool" && text !== "Export cancelled") setFailed(path);
    } finally {
      setJob(null);
    }
  };

  const run = async () => {
    setResult(null);
    try {
      const path = await save({ defaultPath: `${name}.sql`, filters: [{ name: "SQL", extensions: ["sql"] }] });
      if (path) await write(path, engine);
    } catch (e) {
      setResult({ saved: false, text: errorMessage(e) });
    }
  };

  return (
    <Dialog title={<>Export {name}</>} onClose={onClose} busy={busy} className="sm wide">
      <div className="sm-body">
        {error && (
          <div className="banner error" role="alert">
            {error}
          </div>
        )}
        {!info && !error && <div className="field-note">Reading the schema…</div>}
        {info && (
          <>
            <fieldset className="fieldset" disabled={busy}>
              <legend className="ddl-h">Contents</legend>
              <div className="check-row">
                {CONTENTS.map(([value, label]) => (
                  <label key={value} className="check">
                    <input type="radio" name="contents" checked={contents === value} onChange={() => setContents(value)} />
                    {label}
                  </label>
                ))}
              </div>
            </fieldset>
            <fieldset className="fieldset" disabled={busy}>
              <legend className="ddl-h">Include</legend>
              <div className="check-row">
                {info.kinds.map(({ kind }) => (
                  <label key={kind} className="check">
                    <input type="checkbox" checked={chosen.has(kind)} disabled={!enabled.has(kind)} onChange={() => toggle(kind)} />
                    {KIND_LABELS[kind]}
                  </label>
                ))}
              </div>
            </fieldset>
            {missingNeeds(info, chosen, contents).map((warning) => (
              <div key={warning} className="field-note field-error">
                {warning}
              </div>
            ))}
            {unusable !== null && <div className="field-note">Using the built-in exporter: {unusable}.</div>}
            {usable !== null && (
              <fieldset className="fieldset" disabled={busy}>
                <legend className="ddl-h">Exporter</legend>
                <div className="check-row">
                  {(
                    [
                      ["tool", usable],
                      ["built_in", "Built-in exporter"],
                    ] as const
                  ).map(([value, label]) => (
                    <label key={value} className="check">
                      <input type="radio" name="exporter" checked={engine === value} onChange={() => setPreferred(value)} />
                      {label}
                    </label>
                  ))}
                </div>
              </fieldset>
            )}
            {notIncluded.length > 0 && (
              <div className="field-note">
                Not included:
                <ul>
                  {notIncluded.map((item) => (
                    <li key={item}>{item}</li>
                  ))}
                </ul>
              </div>
            )}
          </>
        )}
        {previewing &&
          (preview.error ? (
            <div className="field-note">{preview.error}</div>
          ) : (
            <label className="field">
              {engine === "tool" ? "Script (preview from the built-in exporter)" : "Script"}
              <textarea className="mono" rows={12} readOnly spellCheck={false} value={preview.loading || settled !== wanted ? "Reading the schema…" : (preview.data ?? "")} />
            </label>
          ))}
        {busy && (
          <div className="field-note" aria-live="polite">
            {progress ? `Writing ${progress.object} · ${formatBytes(progress.bytes)}` : "Starting…"}
          </div>
        )}
        {result && (
          <div className={result.saved ? "field-note" : "banner error"} role={result.saved ? "status" : "alert"}>
            {result.text}
          </div>
        )}
        {failed && !busy && (
          <div>
            <Button onClick={() => void write(failed, "built_in")}>Use the built-in exporter</Button>
          </div>
        )}
      </div>
      <div className="dialog-foot">
        {job ? (
          <Button onClick={() => void api.cancelExport(job)}>Cancel export</Button>
        ) : (
          <Button onClick={onClose}>Close</Button>
        )}
        <Button variant="primary" disabled={!info || !ready || busy} onClick={() => void run()}>
          Save as .sql
        </Button>
      </div>
    </Dialog>
  );
}
