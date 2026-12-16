import { useCallback, useEffect, useRef, useState } from "react";
import { api, errorMessage, type FindResult } from "../lib/api";
import { describe, documentKey, fieldNames, shellTokens, summary } from "../lib/ejson";
import { hasNext, rangeText, type PageInfo } from "../lib/paging";
import { Icon, PATHS } from "./Icon";
import type { Conn, Status } from "../lib/types";

type View = "tree" | "table" | "json";

const LATER = "Not built yet";
const DEFAULTS = { filter: "", sort: "", project: "", limit: "25" };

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

  const find = useCallback(
    async (query: typeof DEFAULTS, pages: number[] = [0]) => {
      const limit = Number(query.limit);
      if (!Number.isInteger(limit) || limit < 1 || limit > 1000) {
        setError("Limit: enter a whole number from 1 to 1000");
        return;
      }
      const ticket = ++latest.current;
      setRunning(true);
      setError(null);
      try {
        const found = await api.mongoFind(conn.id, { database, collection, ...query, limit, skip: pages[pages.length - 1] });
        // A slower, older find must not replace a newer one.
        if (ticket !== latest.current) return;
        setResult(found);
        setApplied(query);
        setStarts(pages);
        // The first document starts expanded.
        setOpen(new Set(found.documents.length ? [documentKey(found.documents[0], 0)] : []));
      } catch (e) {
        if (ticket !== latest.current) return;
        setResult(null);
        setError(errorMessage(e));
      }
      setRunning(false);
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

  useEffect(() => {
    if (active) onStatus(result ? { rows: `${result.documents.length} document${result.documents.length === 1 ? "" : "s"} · ${result.elapsed_ms} ms` } : {});
  }, [active, result, onStatus]);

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

  const docs = result?.documents ?? [];
  const columns = view === "table" ? fieldNames(docs) : [];

  return (
    <div className="collection">
      <div className="collection-head">
        <h1>
          <span>{database}.</span>
          {collection}
        </h1>
        {result && result.matched !== null && <span className="pill grey">{result.matched.toLocaleString()} match</span>}
        <span className="spacer" />
        {["Insert document", "Aggregate", "Indexes", "Export"].map((label) => (
          <button key={label} type="button" className="btn" disabled title={LATER}>
            {label}
          </button>
        ))}
      </div>

      <form
        className="find-bar"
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
      {page && (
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
      {result?.truncated && <div className="banner warn">These documents are large, so this page holds only {docs.length}. Project fewer fields or lower the limit.</div>}

      <div className="doc-scroll">
        {result && docs.length === 0 && <p className="tree-empty">No documents match.</p>}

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
                  <button type="button" className="btn small" disabled title={LATER}>
                    Edit
                  </button>
                  <button type="button" className="btn small" onClick={() => copy(doc)}>
                    Copy
                  </button>
                  <button type="button" className="btn small" disabled title={LATER}>
                    Delete
                  </button>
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
    </div>
  );
}
