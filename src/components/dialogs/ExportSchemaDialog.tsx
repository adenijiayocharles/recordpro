import { useState } from "react";
import { save } from "@tauri-apps/plugin-dialog";
import { Dialog } from "@/components/dialogs/Dialog";
import { Button } from "@/components/common/ui";
import { api, errorMessage } from "@/lib/api";
import { useLoad } from "@/lib/hooks/useLoad";
import type { Conn } from "@/lib/types";

/** A schema's structure as one script, shown before it is saved. No rows are read. */
export function ExportSchemaDialog({ conn, schema, onClose }: { conn: Conn; schema: string; onClose: () => void }) {
  const { data: script, error } = useLoad(() => api.schemaDdl(conn.id, schema), `${conn.id}|${schema}`);
  const [result, setResult] = useState<{ saved: boolean; text: string } | null>(null);
  const name = conn.config.driver === "sqlite" ? conn.config.name : schema;

  const saveScript = async () => {
    if (!script) return;
    setResult(null);
    try {
      const path = await save({ defaultPath: `${name}.sql`, filters: [{ name: "SQL", extensions: ["sql"] }] });
      // The system dialog has already asked about replacing a file.
      if (path) setResult({ saved: true, text: `Saved to ${await api.saveText(path, script, true)}` });
    } catch (e) {
      setResult({ saved: false, text: errorMessage(e) });
    }
  };

  return (
    <Dialog title={<>Export structure of {name}</>} onClose={onClose} className="sm wide">
      <div className="sm-body">
        <div className="field-note">Tables, views, indexes and keys, without any rows.</div>
        {error ? (
          <div className="banner error" role="alert">
            {error}
          </div>
        ) : (
          <label className="field">
            Script
            <textarea className="mono" rows={16} readOnly spellCheck={false} value={script ?? "Reading the schema…"} />
          </label>
        )}
        {result && (
          <div className={result.saved ? "field-note" : "banner error"} role={result.saved ? "status" : "alert"}>
            {result.text}
          </div>
        )}
      </div>
      <div className="dialog-foot">
        <Button type="button" onClick={onClose}>
          Close
        </Button>
        <Button type="button" variant="primary" disabled={!script} onClick={() => void saveScript()}>
          Save as .sql
        </Button>
      </div>
    </Dialog>
  );
}
