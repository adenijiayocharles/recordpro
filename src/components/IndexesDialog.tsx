import { useCallback, useEffect, useId, useState } from "react";
import { api, errorMessage, type IndexInfo } from "../lib/api";
import { describe } from "../lib/ejson";
import { ConfirmDialog } from "./ConfirmDialog";
import { Icon, PATHS } from "./Icon";
import type { Conn } from "../lib/types";
import { Button, TextInput } from "./ui";

interface Props {
  conn: Conn;
  database: string;
  collection: string;
  readOnly: boolean;
  onClose: () => void;
}

const BLANK = { keys: "", name: "", unique: false, sparse: false, ttl: "", partial: "" };

const keyText = (keys: [string, string][]) => keys.map(([field, kind]) => `${field}: ${/^-?\d+$/.test(kind) ? kind : JSON.stringify(kind)}`).join(", ");

/** Lists a collection's indexes, builds new ones and drops old ones. */
export function IndexesDialog({ conn, database, collection, readOnly, onClose }: Props) {
  const titleId = useId();
  const [indexes, setIndexes] = useState<IndexInfo[] | null>(null);
  const [form, setForm] = useState(BLANK);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [made, setMade] = useState<string | null>(null);
  const [dropping, setDropping] = useState<string | null>(null);

  const load = useCallback(async () => {
    try {
      setIndexes(await api.mongoIndexes(conn.id, database, collection));
    } catch (e) {
      setError(errorMessage(e));
    }
  }, [conn.id, database, collection]);

  useEffect(() => {
    void load();
  }, [load]);

  useEffect(() => {
    const onKey = (e: KeyboardEvent) => e.key === "Escape" && !busy && !dropping && onClose();
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, [onClose, busy, dropping]);

  const ttl = form.ttl.trim();
  const ttlBad = ttl !== "" && !/^\d+$/.test(ttl);
  const set = <K extends keyof typeof BLANK>(key: K, value: (typeof BLANK)[K]) => setForm((f) => ({ ...f, [key]: value }));

  const create = async () => {
    setBusy(true);
    setError(null);
    setMade(null);
    try {
      const name = await api.mongoCreateIndex(conn.id, {
        database,
        collection,
        keys: form.keys,
        name: form.name,
        unique: form.unique,
        sparse: form.sparse,
        ttl_seconds: ttl === "" ? null : Number(ttl),
        partial_filter: form.partial,
      });
      setMade(name);
      setForm(BLANK);
      await load();
    } catch (e) {
      setError(errorMessage(e));
    } finally {
      setBusy(false);
    }
  };

  const drop = async (name: string) => {
    setDropping(null);
    setBusy(true);
    setError(null);
    setMade(null);
    try {
      await api.mongoDropIndex(conn.id, database, collection, name);
      await load();
    } catch (e) {
      setError(errorMessage(e));
    } finally {
      setBusy(false);
    }
  };

  return (
    <div className="overlay" onMouseDown={(e) => e.target === e.currentTarget && !busy && onClose()}>
      <div className="dialog indexes-dialog" role="dialog" aria-modal="true" aria-labelledby={titleId}>
        <div className="dialog-head">
          <h1 id={titleId}>
            Indexes <span className="dim">· {database}.{collection}</span>
          </h1>
          <button type="button" className="icon-btn" aria-label="Close" disabled={busy} onClick={onClose}>
            <Icon d={PATHS.close} size={16} />
          </button>
        </div>
        <div className="indexes-body">
          <table className="index-table">
            <thead>
              <tr>
                <th scope="col">Name</th>
                <th scope="col">Keys</th>
                <th scope="col">Options</th>
                <th scope="col">
                  <span className="sr-only">Actions</span>
                </th>
              </tr>
            </thead>
            <tbody>
              {indexes === null && (
                <tr>
                  <td colSpan={4} className="dim">
                    Loading…
                  </td>
                </tr>
              )}
              {indexes?.map((ix) => {
                const options = [
                  ix.unique && "unique",
                  ix.sparse && "sparse",
                  ix.ttl_seconds !== null && `expires after ${ix.ttl_seconds.toLocaleString()} s`,
                  ix.partial_filter != null && `partial ${describe(ix.partial_filter).text}`,
                ].filter(Boolean);
                return (
                  <tr key={ix.name}>
                    <td className="mono">{ix.name}</td>
                    <td className="mono">{keyText(ix.keys)}</td>
                    <td className="dim">{options.join(" · ") || "—"}</td>
                    <td className="index-actions">
                      <Button type="button" variant="danger" disabled={busy || readOnly || ix.name === "_id_"} title={ix.name === "_id_" ? "The _id index cannot be dropped" : readOnly ? "This data source is read-only" : undefined} onClick={() => setDropping(ix.name)}>
                        Drop
                      </Button>
                    </td>
                  </tr>
                );
              })}
            </tbody>
          </table>

          <form
            className="index-form"
            onSubmit={(e) => {
              e.preventDefault();
              void create();
            }}
          >
            <h2>New index</h2>
            <label className="field">
              Keys
              <TextInput type="text" className="mono" value={form.keys} placeholder='{ "user_id": 1, "started_at": -1 }' spellCheck={false} disabled={readOnly} onChange={(e) => set("keys", e.target.value)} />
            </label>
            <div className="field-grid">
              <label className="field grow">
                <span>
                  Name <span className="dim">(optional)</span>
                </span>
                <TextInput type="text" className="mono" value={form.name} placeholder="Chosen by the server" spellCheck={false} disabled={readOnly} onChange={(e) => set("name", e.target.value)} />
              </label>
              <label className="field narrow">
                Expire after (s)
                <TextInput type="text" inputMode="numeric" className="mono" value={form.ttl} placeholder="Never" disabled={readOnly} aria-invalid={ttlBad} onChange={(e) => set("ttl", e.target.value)} />
              </label>
            </div>
            <label className="field">
              <span>
                Partial filter <span className="dim">(optional)</span>
              </span>
              <TextInput type="text" className="mono" value={form.partial} placeholder='{ "status": "active" }' spellCheck={false} disabled={readOnly} onChange={(e) => set("partial", e.target.value)} />
            </label>
            <div className="index-checks">
              <label className="check">
                <input type="checkbox" checked={form.unique} disabled={readOnly} onChange={(e) => set("unique", e.target.checked)} />
                Unique
              </label>
              <label className="check">
                <input type="checkbox" checked={form.sparse} disabled={readOnly} onChange={(e) => set("sparse", e.target.checked)} />
                Sparse
              </label>
            </div>
            <p className="field-note">Directions are 1 or -1; other kinds are written as text, such as "text", "2dsphere" or "hashed". Building an index on a large collection can take a while.</p>
            {readOnly && <div className="banner notice">This data source is read-only, so indexes cannot be changed.</div>}
            {error && (
              <div className="banner error" role="alert">
                {error}
              </div>
            )}
            {made && (
              <div className="banner ok" role="status">
                Created index {made}
              </div>
            )}
            <div className="index-submit">
              <Button type="submit" variant="primary" disabled={busy || readOnly || ttlBad || form.keys.trim() === ""}>
                {busy ? "Working…" : "Create index"}
              </Button>
            </div>
          </form>
        </div>
        <div className="dialog-foot">
          <Button type="button" disabled={busy} onClick={onClose}>
            Close
          </Button>
        </div>
      </div>
      {dropping && <ConfirmDialog title="Drop this index?" message={`Queries that rely on ${dropping} will get slower, and a unique index stops enforcing its rule. You can build it again, which takes time on a large collection.`} confirmLabel="Drop index" onCancel={() => setDropping(null)} onConfirm={() => void drop(dropping)} />}
    </div>
  );
}
