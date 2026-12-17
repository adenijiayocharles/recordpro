import { useCallback, useEffect, useRef, useState } from "react";
import { api, errorMessage, type AggregateResult, type FindResult } from "../lib/api";
import { describe, documentKey, fieldNames, idText, pretty, shellTokens, summary } from "../lib/ejson";
import { hasNext, rangeText, type PageInfo } from "../lib/paging";
import { CollectionExportDialog } from "./CollectionExportDialog";
import { ConfirmDialog } from "./ConfirmDialog";
import { DocumentDialog } from "./DocumentDialog";
import { Icon, PATHS } from "./Icon";
import { IndexesDialog } from "./IndexesDialog";
import type { Conn, Status } from "../lib/types";

type View = "tree" | "table" | "json";

const DEFAULTS = { filter: "", sort: "", project: "", limit: "25" };
const NEW_DOCUMENT = "{\n  \n}";
const NEW_PIPELINE = '[\n  { "$match": { } },\n  { "$limit": 10 }\n]';
const READ_ONLY = "This data source is read-only";

const copy = (doc: unknown) => void navigator.clipboard?.writeText(JSON.stringify(doc, null, 2)).catch(() => undefined);

function Fields({ value, depth, path, open, onToggle }: { value: unknown; depth: number; path: string; open: Set<string>; onToggle: (path: string) => void }) {
  return (
    <>
      {(describe(value).entries ?? []).map(([key, item]) => {
        const d = describe(item);
        const child = `${path}/${key}`;
        const expanded = open.has(child);
        return (
          <div key={key}>
            <div className="doc-field" style={{ paddingLeft: 14 + depth * 20 }}>
              {d.entries ? (
                <button type="button" className="doc-twisty" aria-label={`${expanded ? "Collapse" : "Expand"} ${key}`} aria-expanded={expanded} onClick={() => onToggle(child)}>
                  <span className={"chev" + (expanded ? " open" : "")}>
                    <Icon d={PATHS.chevron} size={10} width={2.5} />
                  </span>
                </button>
              ) : (
                <span className="doc-twisty" />
              )}
              <span className="ej-key">{key}</span>
              <span className={"doc-value ej-" + d.kind}>{d.text}</span>
              <span className="doc-type">{d.type}</span>
            </div>
            {d.entries && expanded && <Fields value={item} depth={depth + 1} path={child} open={open} onToggle={onToggle} />}
          </div>
        );
      })}
    </>
  );
}

interface Props {
  conn: Conn;
  database: string;
  collection: string;
  active: boolean;
  onStatus: (s: Status) => void;
}

export function CollectionView({ conn, database, collection, active, onStatus }: Props) {
  const [form, setForm] = useState(DEFAULTS);
  const [view, setView] = useState<View>("tree");
  const [result, setResult] = useState<FindResult | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [running, setRunning] = useState(false);
  const [open, setOpen] = useState<Set<string>>(new Set());
  const latest = useRef(0);
  /** The query on screen; paging repeats it, whatever the boxes now say. */
  const [applied, setApplied] = useState(DEFAULTS);
  /** `skip` of every page up to the one shown, for going back. */
  const [starts, setStarts] = useState([0]);
  const [mode, setMode] = useState<"find" | "aggregate">("find");
  const [pipeline, setPipeline] = useState(NEW_PIPELINE);
  const [agg, setAgg] = useState<AggregateResult | null>(null);
  const [inserting, setInserting] = useState(false);
  const [editing, setEditing] = useState<unknown>(null);
  const [deleting, setDeleting] = useState<unknown>(null);
  const [showIndexes, setShowIndexes] = useState(false);
  const [exporting, setExporting] = useState(false);
  const readOnly = conn.config.advanced.read_only;

  const find = useCallback(
    async (query: typeof DEFAULTS, pages: number[] = [0]): Promise<FindResult | null> => {
      const limit = Number(query.limit);
      if (!Number.isInteger(limit) || limit < 1 || limit > 1000) {
        setError("Limit: enter a whole number from 1 to 1000");
        return null;
      }
      const ticket = ++latest.current;
      setRunning(true);
      setError(null);
      try {
        const found = await api.mongoFind(conn.id, { database, collection, ...query, limit, skip: pages[pages.length - 1] });
        // A slower, older find must not replace a newer one.
        if (ticket !== latest.current) return null;
        setResult(found);
        setApplied(query);
        setStarts(pages);
        // The first document starts expanded.
        setOpen(new Set(found.documents.length ? [documentKey(found.documents[0], 0)] : []));
        setRunning(false);
        return found;
      } catch (e) {
        if (ticket !== latest.current) return null;
        setResult(null);
        setError(errorMessage(e));
        setRunning(false);
        return null;
      }
    },
    [conn.id, database, collection],
  );

  useEffect(() => {
    void find(DEFAULTS);
  }, [find]);

  const page: PageInfo | null = result && {
    skip: starts[starts.length - 1],
    count: result.documents.length,
    limit: Number(applied.limit),
    matched: result.matched,
    truncated: result.truncated,
  };

  const shown = mode === "aggregate" ? agg : result;
  useEffect(() => {
    if (active) onStatus(shown ? { rows: `${shown.documents.length} document${shown.documents.length === 1 ? "" : "s"} · ${shown.elapsed_ms} ms` } : {});
  }, [active, shown, onStatus]);

  /** Runs the pipeline. Shares the ticket with find, so an older answer never lands late. */
  const runPipeline = async () => {
    const ticket = ++latest.current;
    setRunning(true);
    setError(null);
    try {
      const out = await api.mongoAggregate(conn.id, database, collection, pipeline);
      if (ticket !== latest.current) return;
      setAgg(out);
      setOpen(new Set(out.documents.length ? [documentKey(out.documents[0], 0)] : []));
    } catch (e) {
      if (ticket !== latest.current) return;
      setAgg(null);
      setError(errorMessage(e));
    }
    setRunning(false);
  };

  /** Shows the page again after a change, stepping back if the change emptied it. */
  const refresh = async () => {
    const found = await find(applied, starts);
    if (found && found.documents.length === 0 && starts.length > 1) await find(applied, starts.slice(0, -1));
  };

  const switchMode = (next: "find" | "aggregate") => {
    latest.current++; // an answer still on its way belongs to the other mode
    setRunning(false);
    setError(null);
    setMode(next);
    const docs = (next === "aggregate" ? agg : result)?.documents ?? [];
    setOpen(new Set(docs.length ? [documentKey(docs[0], 0)] : []));
  };

  // A projection can show only some fields, or a computed _id, so a document read through one is
  // not safe to save over or to find again by the _id on screen.
  const projecting = applied.project.trim() !== "";
  const editBlock = readOnly ? READ_ONLY : projecting ? "Clear Project to change documents: a projection can show only some fields or a different _id" : null;

  const toggle = (path: string) =>
    setOpen((s) => {
      const next = new Set(s);
      if (!next.delete(path)) next.add(path);
      return next;
    });

  const box = (key: keyof typeof DEFAULTS, label: string, placeholder: string) => (
    <label className={"find-box find-" + key}>
      <span className="section-label">{label}</span>
      <input type="text" className="mono" value={form[key]} placeholder={placeholder} spellCheck={false} autoComplete="off" onChange={(e) => setForm((f) => ({ ...f, [key]: e.target.value }))} />
    </label>
  );

  const docs = shown?.documents ?? [];
  const columns = view === "table" ? fieldNames(docs) : [];

  return (
    <div className="collection">
      <div className="collection-head">
        <h1>
          <span>{database}.</span>
          {collection}
        </h1>
        {mode === "find" && result && result.matched !== null && <span className="pill grey">{result.matched.toLocaleString()} match</span>}
        <span className="spacer" />
        <button type="button" className="btn primary" disabled={readOnly} title={readOnly ? READ_ONLY : undefined} onClick={() => setInserting(true)}>
          Insert document
        </button>
        <button type="button" className={"btn" + (mode === "aggregate" ? " active" : "")} aria-pressed={mode === "aggregate"} onClick={() => switchMode(mode === "aggregate" ? "find" : "aggregate")}>
          Aggregate
        </button>
        <button type="button" className="btn" onClick={() => setShowIndexes(true)}>
          Indexes
        </button>
        <button type="button" className="btn" onClick={() => setExporting(true)}>
          Export
        </button>
      </div>

      {mode === "aggregate" && (
        <form
          className="agg-bar"
          onSubmit={(e) => {
            e.preventDefault();
            void runPipeline();
          }}
        >
          <label className="find-box">
            <span className="section-label">Pipeline</span>
            <textarea
              className="mono agg-editor"
              value={pipeline}
              spellCheck={false}
              autoComplete="off"
              onChange={(e) => setPipeline(e.target.value)}
              onKeyDown={(e) => {
                if (e.key === "Enter" && (e.metaKey || e.ctrlKey)) {
                  e.preventDefault();
                  void runPipeline();
                }
              }}
            />
          </label>
          <div className="agg-actions">
            <button type="submit" className="btn primary" disabled={running}>
              {running ? "Running…" : "Run"}
            </button>
            <button type="button" className="btn" onClick={() => setPipeline(NEW_PIPELINE)}>
              Reset
            </button>
            <span className="dim">Reads only: $out and $merge are not run. ⌘↵ runs it.</span>
          </div>
        </form>
      )}

      <form
        className="find-bar"
        hidden={mode === "aggregate"}
        onSubmit={(e) => {
          e.preventDefault();
          void find(form);
        }}
      >
        {box("filter", "Filter", '{ "status": "active" }')}
        {box("sort", "Sort", '{ "created_at": -1 }')}
        {box("project", "Project", "{ }")}
        {box("limit", "Limit", "25")}
        <button type="submit" className="btn primary">
          {running ? "Finding…" : "Find"}
        </button>
        <button
          type="button"
          className="btn"
          onClick={() => {
            setForm(DEFAULTS);
            void find(DEFAULTS);
          }}
        >
          Reset
        </button>
      </form>

      <div className="doc-toolbar">
      <div className="segmented view-switch" role="group" aria-label="View">
        {(["tree", "table", "json"] as View[]).map((v) => (
          <button key={v} type="button" aria-pressed={view === v} className={"seg" + (view === v ? " active" : "")} onClick={() => setView(v)}>
            {v === "tree" ? "Tree" : v === "table" ? "Table" : "JSON"}
          </button>
        ))}
      </div>
      {mode === "find" && page && (
        <div className="pager">
          <button type="button" aria-label="Previous page" disabled={running || starts.length === 1} onClick={() => void find(applied, starts.slice(0, -1))}>
            <Icon d={PATHS.prev} size={14} />
          </button>
          <span className="pager-text" aria-live="polite">
            {rangeText(page)}
          </span>
          <button type="button" aria-label="Next page" disabled={running || !hasNext(page)} onClick={() => void find(applied, [...starts, page.skip + page.count])}>
            <Icon d={PATHS.next} size={14} />
          </button>
        </div>
      )}
      </div>

      {error && (
        <div className="banner error" role="alert">
          {error}
        </div>
      )}
      {shown?.truncated && <div className="banner warn">These documents are large, so this page holds only {docs.length}. Project fewer fields or lower the limit.</div>}
      {mode === "aggregate" && agg?.capped && <div className="banner warn">The pipeline returned more than 1,000 documents. Showing the first 1,000; add a $limit stage to see a chosen set.</div>}

      <div className="doc-scroll">
        {mode === "aggregate" && !agg && !running && !error && <p className="tree-empty">Write a pipeline and press Run.</p>}
        {shown && docs.length === 0 && <p className="tree-empty">{mode === "aggregate" ? "The pipeline returned no documents." : "No documents match."}</p>}

        {view === "tree" &&
          docs.map((doc, i) => {
            const key = documentKey(doc, i);
            const expanded = open.has(key);
            const count = describe(doc).entries?.length ?? 0;
            return (
              <div key={key} className="doc-card">
                <div className="doc-head">
                  <button type="button" className="doc-summary" aria-expanded={expanded} onClick={() => toggle(key)}>
                    <span className={"chev" + (expanded ? " open" : "")}>
                      <Icon d={PATHS.chevron} size={12} width={2.2} />
                    </span>
                    <span className="mono ellipsis">{summary(doc)}</span>
                  </button>
                  <span className="dim">
                    {count} field{count === 1 ? "" : "s"}
                  </span>
                  {mode === "find" && (
                    <button type="button" className="btn small" disabled={editBlock !== null || idText(doc) === null} title={editBlock ?? (idText(doc) === null ? "This document has no _id to find it by" : undefined)} onClick={() => setEditing(doc)}>
                      Edit
                    </button>
                  )}
                  <button type="button" className="btn small" onClick={() => copy(doc)}>
                    Copy
                  </button>
                  {mode === "find" && (
                    <button type="button" className="btn small danger" disabled={editBlock !== null || idText(doc) === null} title={editBlock ?? (idText(doc) === null ? "This document has no _id to find it by" : undefined)} onClick={() => setDeleting(doc)}>
                      Delete
                    </button>
                  )}
                </div>
                {expanded && (
                  <div className="doc-body">
                    <Fields value={doc} depth={0} path={key} open={open} onToggle={toggle} />
                  </div>
                )}
              </div>
            );
          })}

        {view === "table" && docs.length > 0 && (
          <div className="doc-table-wrap">
            <table className="doc-table">
              <thead>
                <tr>
                  {columns.map((c) => (
                    <th key={c} scope="col">
                      {c}
                    </th>
                  ))}
                </tr>
              </thead>
              <tbody>
                {docs.map((doc, i) => {
                  const fields = new Map(describe(doc).entries);
                  return (
                    <tr key={documentKey(doc, i)}>
                      {columns.map((c) => {
                        // A missing field is left blank, which differs from null.
                        if (!fields.has(c)) return <td key={c} />;
                        const d = describe(fields.get(c));
                        return (
                          <td key={c} className={"ej-" + d.kind} title={d.text}>
                            {d.text}
                          </td>
                        );
                      })}
                    </tr>
                  );
                })}
              </tbody>
            </table>
          </div>
        )}

        {view === "json" && docs.length > 0 && (
          <pre className="doc-json">
            {docs.map((doc, i) => (
              <div key={documentKey(doc, i)}>
                {shellTokens(doc).map((t, j) => (
                  <span key={j} className={t.kind === "key" ? "ej-key" : "ej-" + t.kind}>
                    {t.text}
                  </span>
                ))}
              </div>
            ))}
          </pre>
        )}
      </div>

      {inserting && (
        <DocumentDialog
          title="Insert document"
          initial={NEW_DOCUMENT}
          caret={4}
          submitLabel="Insert"
          note='Write Extended JSON. Plain numbers become Int32, Int64 or Double by size; to set a type, write { "$numberLong": "5" }, { "$oid": "…" } or { "$date": "2026-12-14T09:12:44Z" }. Leave out _id and the server adds one.'
          onClose={() => setInserting(false)}
          onSubmit={async (text) => {
            await api.mongoInsert(conn.id, database, collection, text);
            setInserting(false);
            await refresh();
          }}
        />
      )}
      {editing !== null && (
        <DocumentDialog
          title="Edit document"
          initial={pretty(editing)}
          submitLabel="Save"
          note="Shown as canonical Extended JSON so every field keeps its type. Saving replaces the whole document, and the _id cannot change."
          onClose={() => setEditing(null)}
          onSubmit={async (text) => {
            await api.mongoReplace(conn.id, database, collection, idText(editing)!, text);
            setEditing(null);
            await refresh();
          }}
        />
      )}
      {deleting !== null && (
        <ConfirmDialog
          title="Delete this document?"
          message={`${summary(deleting)}. It is removed from ${database}.${collection} and cannot be brought back.`}
          confirmLabel="Delete document"
          onCancel={() => setDeleting(null)}
          onConfirm={() => {
            const doc = deleting;
            setDeleting(null);
            api
              .mongoDelete(conn.id, database, collection, idText(doc)!)
              .then(refresh)
              .catch((e) => setError(errorMessage(e)));
          }}
        />
      )}
      {showIndexes && <IndexesDialog conn={conn} database={database} collection={collection} readOnly={readOnly} onClose={() => setShowIndexes(false)} />}
      {exporting && <CollectionExportDialog conn={conn} query={{ database, collection, filter: applied.filter, sort: applied.sort, project: applied.project }} onClose={() => setExporting(false)} />}
    </div>
  );
}
