import { useCallback, useEffect, useRef, useState } from "react";
import { api, errorMessage, type RedisEdit, type RedisKey, type RedisKeyDetail, type RedisKind } from "../lib/api";
import { REDIS_KINDS, formatLength, formatTtl, kindColor, kindLabel, prettyText } from "../lib/redis";
import { formatBytes } from "../lib/schemaTools";
import { ConfirmDialog } from "./ConfirmDialog";
import { Icon, PATHS } from "./Icon";
import { RedisFormDialog, type FormField } from "./RedisFormDialog";
import type { Conn, Status } from "../lib/types";
import { Button, TextInput } from "./ui";

interface Props {
  conn: Conn;
  db: number;
  /** The key pattern to start from, such as `session:*`. */
  pattern: string;
  active: boolean;
  onStatus: (s: Status) => void;
}

const PAGE = 500;
const READ_ONLY = "This data source is read-only";
const MAX_LINES = 200;

type Dialog =
  | { kind: "string" }
  | { kind: "rename" }
  | { kind: "ttl" }
  /** `row` is the entry being changed, or none to add one. */
  | { kind: "entry"; row?: [string, string] };

interface ConsoleLine {
  cmd: string;
  text: string;
  error: boolean;
}

export function RedisView({ conn, db, pattern: initial, active, onStatus }: Props) {
  const [typed, setTyped] = useState(initial);
  const [applied, setApplied] = useState(initial);
  const [kind, setKind] = useState<RedisKind | null>(null);
  const [keys, setKeys] = useState<RedisKey[]>([]);
  const [cursor, setCursor] = useState("0");
  const [dbSize, setDbSize] = useState(0);
  const [skipped, setSkipped] = useState(0);
  const [loading, setLoading] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [selected, setSelected] = useState<string | null>(null);
  const [detail, setDetail] = useState<RedisKeyDetail | null>(null);
  const [detailError, setDetailError] = useState<string | null>(null);
  const [offset, setOffset] = useState(0);
  const [memory, setMemory] = useState<string | null>(null);
  const [dialog, setDialog] = useState<Dialog | null>(null);
  const [dialogError, setDialogError] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);
  const [deleting, setDeleting] = useState(false);
  const [removing, setRemoving] = useState<[string, string] | null>(null);
  const [lines, setLines] = useState<ConsoleLine[]>([]);
  const [input, setInput] = useState("");
  const [recall, setRecall] = useState<number | null>(null);
  const [running, setRunning] = useState(false);
  const [confirmLine, setConfirmLine] = useState<{ line: string; why: string } | null>(null);
  const outputRef = useRef<HTMLDivElement>(null);
  const readOnly = conn.config.advanced.read_only;
  // Only the newest request may change what is shown.
  const scanSeq = useRef(0);
  const keySeq = useRef(0);

  const scan = useCallback(
    async (reset: boolean, from: string) => {
      const seq = ++scanSeq.current;
      setLoading(true);
      setError(null);
      try {
        const r = await api.redisScan(conn.id, db, applied, kind, reset ? "0" : from);
        if (seq !== scanSeq.current) return;
        setKeys((k) => (reset ? r.keys : [...k, ...r.keys.filter((n) => !k.some((o) => o.name === n.name))]));
        setCursor(r.cursor);
        setDbSize(r.db_size);
        setSkipped(r.skipped);
      } catch (e) {
        if (seq === scanSeq.current) setError(errorMessage(e));
      } finally {
        if (seq === scanSeq.current) setLoading(false);
      }
    },
    [conn.id, db, applied, kind],
  );

  useEffect(() => {
    setKeys([]);
    setCursor("0");
    void scan(true, "0");
  }, [scan]);

  useEffect(() => {
    api.redisMemory(conn.id).then(setMemory).catch(() => setMemory(null));
  }, [conn.id]);

  const open = useCallback(
    async (name: string, at: number) => {
      const seq = ++keySeq.current;
      setSelected(name);
      setDetailError(null);
      try {
        const d = await api.redisKey(conn.id, db, name, at);
        if (seq !== keySeq.current) return;
        setDetail(d);
        setOffset(at);
      } catch (e) {
        if (seq !== keySeq.current) return;
        setDetail(null);
        setDetailError(errorMessage(e));
      }
    },
    [conn.id, db],
  );

  useEffect(() => {
    if (!active) return;
    const more = cursor !== "0";
    onStatus({ rows: `${keys.length.toLocaleString()}${more ? "+" : ""} of ${dbSize.toLocaleString()} keys${memory ? ` · ${memory} used` : ""}` });
  }, [active, keys.length, cursor, dbSize, memory, onStatus]);

  const closeDialog = () => {
    setDialog(null);
    setDialogError(null);
  };

  /** Run one change; on success close the dialog and read the key (and, if it moved or went, the list) again. */
  const apply = async (change: () => Promise<void>, listChanged: boolean) => {
    setBusy(true);
    setDialogError(null);
    try {
      await change();
      closeDialog();
      setDeleting(false);
      setRemoving(null);
      if (listChanged) {
        setSelected(null);
        setDetail(null);
        void scan(true, "0");
      } else if (selected) {
        void open(selected, offset);
      }
    } catch (e) {
      setDialogError(errorMessage(e));
      setDeleting(false);
      setRemoving(null);
    } finally {
      setBusy(false);
    }
  };

  const edit = (change: RedisEdit) => apply(() => api.redisEdit(conn.id, db, detail!.name, change), false);

  /** The change that saves a form for this kind of key, or a message if the form is wrong. */
  const entryEdit = (kind: string, v: Record<string, string>, adding: boolean): RedisEdit | string => {
    switch (kind) {
      case "hash":
        return { op: "hash_set", field: v.field, value: v.value };
      case "list":
        return adding ? { op: "list_push", value: v.value } : { op: "list_set", index: Number(v.index), value: v.value };
      case "set":
        return { op: "set_add", member: v.member };
      default: {
        const score = Number(v.score);
        if (v.score.trim() === "" || !Number.isFinite(score)) return "A score must be a number";
        return { op: "z_add", member: v.member, score };
      }
    }
  };

  const removeEdit = (kind: string, row: [string, string]): RedisEdit =>
    kind === "hash" ? { op: "hash_delete", field: row[0] } : kind === "set" ? { op: "set_remove", member: row[1] } : { op: "z_remove", member: row[0] };

  const entryFields = (kind: string, row?: [string, string]): FormField[] => {
    switch (kind) {
      case "hash":
        return [
          { name: "field", label: "Field", value: row?.[0] ?? "", fixed: !!row },
          { name: "value", label: "Value", value: row?.[1] ?? "", multiline: true },
        ];
      case "list":
        return row
          ? [
              { name: "index", label: "Index", value: row[0], fixed: true },
              { name: "value", label: "Value", value: row[1], multiline: true },
            ]
          : [{ name: "value", label: "Value to add at the end", value: "", multiline: true }];
      case "set":
        return [{ name: "member", label: "Member", value: "" }];
      default:
        return [
          { name: "member", label: "Member", value: row?.[0] ?? "", fixed: !!row },
          { name: "score", label: "Score", value: row?.[1] ?? "", note: "A number, such as 12 or 3.5." },
        ];
    }
  };

  /** Run a console line; a destructive one asks first. */
  const runLine = async (line: string, confirmed: boolean) => {
    setRunning(true);
    try {
      const r = await api.redisCommand(conn.id, db, line, confirmed);
      if (r.confirm) {
        setConfirmLine({ line, why: r.confirm });
        return;
      }
      setLines((l) => [...l, { cmd: line, text: r.text, error: false }].slice(-MAX_LINES));
      if (r.changed) {
        void scan(true, "0");
        if (selected) void open(selected, offset);
      }
    } catch (e) {
      setLines((l) => [...l, { cmd: line, text: errorMessage(e), error: true }].slice(-MAX_LINES));
    } finally {
      setRunning(false);
    }
  };

  useEffect(() => {
    outputRef.current?.scrollTo({ top: outputRef.current.scrollHeight });
  }, [lines]);

  const onConsoleKey = (e: React.KeyboardEvent<HTMLInputElement>) => {
    const past = lines.map((l) => l.cmd);
    if (e.key === "ArrowUp" && past.length) {
      e.preventDefault();
      const at = recall === null ? past.length - 1 : Math.max(0, recall - 1);
      setRecall(at);
      setInput(past[at]);
    } else if (e.key === "ArrowDown" && recall !== null) {
      e.preventDefault();
      const at = recall + 1;
      setRecall(at >= past.length ? null : at);
      setInput(at >= past.length ? "" : past[at]);
    }
  };

  const submitLine = (e: React.FormEvent) => {
    e.preventDefault();
    const line = input.trim();
    if (!line || running) return;
    setInput("");
    setRecall(null);
    if (line.toLowerCase() === "clear") {
      setLines([]);
      return;
    }
    void runLine(line, false);
  };

  const submit = (e: React.FormEvent) => {
    e.preventDefault();
    const next = typed.trim() || "*";
    if (next === applied) void scan(true, "0");
    else setApplied(next);
  };

  const more = cursor !== "0";
  const cliPrompt = `${conn.config.host}:${conn.config.port}${db ? `[${db}]` : ""}>`;
  const pageable = detail && (detail.kind === "list" || detail.kind === "zset");

  return (
    <div className="redis">
      <div className="redis-keys">
        <form className="redis-search" onSubmit={submit}>
          <label className="redis-pattern">
            <Icon d={PATHS.search} size={14} />
            <TextInput type="text" aria-label="Key pattern" value={typed} spellCheck={false} placeholder="*" onChange={(e) => setTyped(e.target.value)} />
          </label>
          <Button type="submit" variant="primary" disabled={loading}>
            Scan
          </Button>
        </form>
        <div className="redis-chips" role="group" aria-label="Key type">
          {[null, ...REDIS_KINDS].map((k) => (
            <button key={k ?? "all"} type="button" className={"redis-chip" + (kind === k ? " on" : "")} aria-pressed={kind === k} onClick={() => setKind(k)}>
              {k ?? "All"}
            </button>
          ))}
        </div>
        {error && (
          <div className="banner error" role="alert">
            {error}
          </div>
        )}
        <div className="redis-list" role="listbox" aria-label="Keys">
          {keys.map((k) => (
            <button key={k.name} type="button" role="option" aria-selected={k.name === selected} className={"redis-key" + (k.name === selected ? " on" : "")} onClick={() => void open(k.name, 0)}>
              <span className="redis-badge" style={{ background: `color-mix(in srgb, ${kindColor(k.kind)} 14%, transparent)`, color: kindColor(k.kind) }}>
                {kindLabel(k.kind)}
              </span>
              <span className="redis-name">{k.name}</span>
              <span className="redis-ttl">{k.ttl_ms >= 0 ? formatTtl(k.ttl_ms) : ""}</span>
            </button>
          ))}
          {!loading && !error && keys.length === 0 && <p className="results-empty">No keys match {applied}{kind ? ` of type ${kind}` : ""}.</p>}
        </div>
        <div className="redis-foot">
          <span>
            {loading ? "Scanning…" : `Showing ${keys.length.toLocaleString()} of ${dbSize.toLocaleString()} keys`}
            {skipped > 0 && ` · ${skipped} not shown (name is not text)`}
          </span>
          {more && !loading && (
            <button type="button" className="link" onClick={() => void scan(false, cursor)}>
              Load more
            </button>
          )}
        </div>
      </div>

      <section className="redis-value" aria-label="Key value">
        {detailError && (
          <div className="banner error" role="alert">
            {detailError}
          </div>
        )}
        {!detail && !detailError && (
          <div className="main-empty">
            <strong>Pick a key</strong>
            <span>Its type, expiry and value show here.</span>
          </div>
        )}
        {detail && (
          <>
            <div className="redis-head">
              <span className="redis-badge big" style={{ background: `color-mix(in srgb, ${kindColor(detail.kind)} 14%, transparent)`, color: kindColor(detail.kind) }}>
                {detail.kind.toUpperCase()}
              </span>
              <h1>{detail.name}</h1>
              <div className="grow" />
              {detail.value.shape === "text" ? (
                <Button variant="primary" disabled={readOnly} title={readOnly ? READ_ONLY : undefined} onClick={() => setDialog({ kind: "string" })}>
                  Edit value
                </Button>
              ) : detail.value.shape === "table" ? (
                <Button variant="primary" disabled={readOnly} title={readOnly ? READ_ONLY : undefined} onClick={() => setDialog({ kind: "entry" })}>
                  Add entry
                </Button>
              ) : null}
              <Button disabled={readOnly} title={readOnly ? READ_ONLY : undefined} onClick={() => setDialog({ kind: "ttl" })}>
                Expiry
              </Button>
              <Button disabled={readOnly} title={readOnly ? READ_ONLY : undefined} onClick={() => setDialog({ kind: "rename" })}>
                Rename
              </Button>
              <Button variant="danger" disabled={readOnly} title={readOnly ? READ_ONLY : undefined} onClick={() => setDeleting(true)}>
                Delete
              </Button>
            </div>
            <dl className="redis-meta">
              <div>
                <dt>TTL</dt>
                <dd>{formatTtl(detail.ttl_ms)}</dd>
              </div>
              <div>
                <dt>Size</dt>
                <dd>{detail.size === null ? "unknown" : formatBytes(detail.size)}</dd>
              </div>
              <div>
                <dt>Encoding</dt>
                <dd className="mono">{detail.encoding ?? "unknown"}</dd>
              </div>
              <div>
                <dt>Length</dt>
                <dd>{formatLength(detail.kind, detail.length)}</dd>
              </div>
            </dl>
            {detail.value.shape === "text" && (
              <>
                {detail.value.binary && (
                  <div className="banner notice" role="note">
                    This value is not text, so some bytes are shown as �.
                  </div>
                )}
                <pre className="redis-text">{prettyText(detail.value.text)}</pre>
                {detail.value.truncated && <p className="redis-more">Only the first 1 MB is shown.</p>}
              </>
            )}
            {detail.value.shape === "table" && (
              <>
                <div className="redis-table-wrap">
                  <table className="redis-table">
                    <thead>
                      <tr>
                        <th scope="col">{detail.value.columns[0]}</th>
                        <th scope="col">{detail.value.columns[1]}</th>
                        {!readOnly && <th scope="col" aria-label="Actions" />}
                      </tr>
                    </thead>
                    <tbody>
                      {detail.value.rows.map((r, i) => (
                        <tr key={i}>
                          <th scope="row">{r[0]}</th>
                          <td>{r[1]}</td>
                          {!readOnly && (
                            <td className="redis-actions">
                              {detail.kind !== "set" && (
                                <button type="button" className="link" onClick={() => setDialog({ kind: "entry", row: r })}>
                                  Edit
                                </button>
                              )}
                              {detail.kind !== "list" && (
                                <button type="button" className="link danger-link" onClick={() => setRemoving(r)}>
                                  Remove
                                </button>
                              )}
                            </td>
                          )}
                        </tr>
                      ))}
                    </tbody>
                  </table>
                </div>
                {(detail.value.truncated || offset > 0) && (
                  <div className="redis-pager">
                    <span>
                      {pageable ? `Items ${(offset + 1).toLocaleString()}–${(offset + detail.value.rows.length).toLocaleString()} of ${detail.length.toLocaleString()}` : `First ${detail.value.rows.length.toLocaleString()} of ${detail.length.toLocaleString()} shown`}
                    </span>
                    {pageable && (
                      <>
                        <Button type="button" disabled={offset === 0} onClick={() => void open(detail.name, Math.max(0, offset - PAGE))}>
                          Previous
                        </Button>
                        <Button type="button" disabled={!detail.value.truncated} onClick={() => void open(detail.name, offset + PAGE)}>
                          Next
                        </Button>
                      </>
                    )}
                  </div>
                )}
              </>
            )}
            {detail.value.shape === "note" && <p className="redis-more">{detail.value.note}</p>}
          </>
        )}
        <div className="redis-console" aria-label="Console">
          <span className="redis-console-title">Console</span>
          <div className="redis-output" ref={outputRef} aria-live="polite">
            {lines.map((l, i) => (
              <div key={i}>
                <div className="redis-prompt">
                  {cliPrompt} <span className="redis-cmd">{l.cmd}</span>
                </div>
                <pre className={"redis-reply" + (l.error ? " err" : "")}>{l.text}</pre>
              </div>
            ))}
          </div>
          <form className="redis-prompt redis-input-row" onSubmit={submitLine}>
            <label htmlFor="redis-cli">{cliPrompt}</label>
            <input id="redis-cli" type="text" className="redis-input" value={input} spellCheck={false} autoComplete="off" placeholder="Type a command" disabled={running} onChange={(e) => setInput(e.target.value)} onKeyDown={onConsoleKey} />
          </form>
        </div>
      </section>
      {dialog?.kind === "string" && detail?.value.shape === "text" && (
        <RedisFormDialog
          title={`Edit ${detail.name}`}
          fields={[{ name: "value", label: "Value", value: detail.value.text, multiline: true, note: detail.value.truncated || detail.value.binary ? "This value is large or not text, so saving here would be refused." : undefined }]}
          submitLabel="Save"
          allowBlank={["value"]}
          error={dialogError}
          busy={busy}
          onCancel={closeDialog}
          onSubmit={(v) => void edit({ op: "set_string", value: v.value })}
        />
      )}
      {dialog?.kind === "entry" && detail && (
        <RedisFormDialog
          title={dialog.row ? `Change an entry of ${detail.name}` : `Add an entry to ${detail.name}`}
          fields={entryFields(detail.kind, dialog.row)}
          submitLabel={dialog.row ? "Save" : "Add"}
          allowBlank={["value"]}
          error={dialogError}
          busy={busy}
          onCancel={closeDialog}
          onSubmit={(v) => {
            const change = entryEdit(detail.kind, v, !dialog.row);
            if (typeof change === "string") setDialogError(change);
            else void edit(change);
          }}
        />
      )}
      {dialog?.kind === "rename" && detail && (
        <RedisFormDialog
          title={`Rename ${detail.name}`}
          fields={[{ name: "name", label: "New name", value: detail.name }]}
          submitLabel="Rename"
          error={dialogError}
          busy={busy}
          onCancel={closeDialog}
          onSubmit={(v) => void apply(() => api.redisRename(conn.id, db, detail.name, v.name), true)}
        />
      )}
      {dialog?.kind === "ttl" && detail && (
        <RedisFormDialog
          title={`Expiry of ${detail.name}`}
          fields={[{ name: "seconds", label: "Expires in (seconds)", value: detail.ttl_ms >= 0 ? String(Math.ceil(detail.ttl_ms / 1000)) : "", placeholder: "Leave empty to never expire", note: "Empty keeps the key for ever. 0 is not allowed; use Delete to remove a key." }]}
          submitLabel="Save"
          allowBlank={["seconds"]}
          error={dialogError}
          busy={busy}
          onCancel={closeDialog}
          onSubmit={(v) => {
            const t = v.seconds.trim();
            if (t !== "" && !/^\d+$/.test(t)) setDialogError("Enter whole seconds, such as 3600");
            else void apply(() => api.redisTtl(conn.id, db, detail.name, t === "" ? null : Number(t)), false);
          }}
        />
      )}
      {deleting && detail && (
        <ConfirmDialog title={`Delete ${detail.name}?`} message={`This removes the key and its ${formatLength(detail.kind, detail.length)} for good. It cannot be undone.`} confirmLabel="Delete" onCancel={() => setDeleting(false)} onConfirm={() => void apply(() => api.redisDelete(conn.id, db, detail.name), true)} />
      )}
      {removing && detail && (
        <ConfirmDialog title="Remove this entry?" message={`“${removing[detail.kind === "set" ? 1 : 0]}” will be removed from ${detail.name}. It cannot be undone.`} confirmLabel="Remove" onCancel={() => setRemoving(null)} onConfirm={() => void apply(() => api.redisEdit(conn.id, db, detail.name, removeEdit(detail.kind, removing)), false)} />
      )}
      {confirmLine && (
        <ConfirmDialog
          title="Run this command?"
          message={`${confirmLine.line}\n\n${confirmLine.why}. It cannot be undone.`}
          confirmLabel="Run"
          onCancel={() => {
            setLines((l) => [...l, { cmd: confirmLine.line, text: "Cancelled", error: true }]);
            setConfirmLine(null);
          }}
          onConfirm={() => {
            const line = confirmLine.line;
            setConfirmLine(null);
            void runLine(line, true);
          }}
        />
      )}
    </div>
  );
}
