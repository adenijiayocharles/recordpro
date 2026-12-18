import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import { formatCount } from "../lib/format";
import { ExportDialog } from "./ExportDialog";
import { ConfirmDialog } from "./ConfirmDialog";
import { bindingFor, show } from "../lib/keymap";
import { useSettings } from "../lib/settings";
import { DataGrid } from "./DataGrid";
import { Icon, PATHS } from "./Icon";
import { SqlEditor, type EditorError } from "./SqlEditor";
import { PlanView } from "./PlanView";
import { api, errorMessage, type ColumnInfo, type Plan, type QueryError, type QueryResult } from "../lib/api";
import { describeColumn } from "../lib/columnKind";
import { statementAt } from "../lib/sql";
import { rangeText } from "../lib/paging";
import { countNodes } from "../lib/schemaTools";
import type { Conn, Status } from "../lib/types";
import { Button } from "./ui";

interface Props {
  conn: Conn;
  initialSql: string;
  autoRun: boolean;
  /** Only the visible console reports to the status bar and answers Run. */
  active: boolean;
  onSql: (sql: string) => void;
  onStatus: (status: Status) => void;
  onOpenHistory: () => void;
  /** Names this console's pinned connection. */
  session: string;
  onOpenInEditor: (sql: string) => void;
  /** Gives the header's Run button a way in. */
  registerRun: (run: (() => void) | null) => void;
  /** Tells the window whether this console holds an open transaction. */
  onTxn: (open: boolean) => void;
}

type Outcome =
  | { kind: "none" }
  | { kind: "running" }
  | { kind: "ok"; result: QueryResult; at: number; sql: string; from: number; skip: number }
  | { kind: "error"; error: QueryError; at: number };

interface LogLine {
  time: string;
  text: string;
  ok: boolean;
}

const clock = (d = new Date()) => d.toTimeString().slice(0, 8);

/** `SELECT id, id` has two columns with one name; the grid needs distinct ids. */
function uniqueColumns(columns: ColumnInfo[]): ColumnInfo[] {
  const seen = new Map<string, number>();
  return columns.map((c) => {
    const n = (seen.get(c.name) ?? 0) + 1;
    seen.set(c.name, n);
    return n === 1 ? c : { ...c, name: `${c.name} (${n})` };
  });
}

export function ConsoleView({ conn, initialSql, autoRun, active, onSql, onStatus, onOpenHistory, session, onOpenInEditor, registerRun, onTxn }: Props) {
  const prefs = useSettings();
  // Manual commit needs a source that can be written to; a read-only one runs each statement alone.
  const manual = prefs.transaction === "manual" && !conn.config.advanced.read_only;
  const [txn, setTxn] = useState(false);
  const [txnBusy, setTxnBusy] = useState(false);
  const [txnError, setTxnError] = useState<string | null>(null);
  const txnRef = useRef(false);
  const setOpen = useCallback(
    (open: boolean) => {
      txnRef.current = open;
      setTxn(open);
      onTxn(open);
    },
    [onTxn],
  );
  const runKey = show(bindingFor("run", useSettings().keys));
  const [outcome, setOutcome] = useState<Outcome>({ kind: "none" });
  const [editorError, setEditorError] = useState<EditorError | null>(null);
  const [log, setLog] = useState<LogLine[]>([]);
  const [tab, setTab] = useState<"result" | "output" | "plan">("result");
  const [plan, setPlan] = useState<{ kind: "none" } | { kind: "running" } | { kind: "ok"; plan: Plan; sql: string; at: number } | { kind: "error"; message: string }>({ kind: "none" });
  const [selected, setSelected] = useState<ColumnInfo | null>(null);
  const [exporting, setExporting] = useState(false);
  const [turning, setTurning] = useState(false);
  const [confirm, setConfirm] = useState<{ text: string; from: number; reason: string } | null>(null);
  const doc = useRef(initialSql);
  const runs = useRef(0);

  const run = useCallback(
    async (text: string, from: number, confirmed = false) => {
      const id = ++runs.current;
      setTurning(false);
      setOutcome({ kind: "running" });
      setEditorError(null);
      setSelected(null);
      let line: LogLine;
      try {
        // In manual mode the first statement opens a transaction that stays until Commit or Rollback.
        if (manual && !txnRef.current) {
          await api.consoleTxn(conn.id, session, "begin", prefs.isolation);
          setOpen(true);
        }
        const r = await api.runQuery(conn.id, text, session, undefined, confirmed);
        if (id !== runs.current) return;
        if (r.status === "error" && r.error.code === "needs_confirm") {
          // Nothing ran. Ask first, then send the same statement again.
          setOutcome({ kind: "none" });
          setConfirm({ text, from, reason: r.error.message });
          return;
        }
        const first = text.trim().split(/\s+/).slice(0, 8).join(" ");
        if (r.status === "ok") {
          // Typing COMMIT or ROLLBACK yourself ends the transaction too.
          if (txnRef.current && /^\s*(commit|rollback|end|abort)\b/i.test(text)) setOpen(false);
          const res = r.result;
          setOutcome({ kind: "ok", result: res, at: Date.now(), sql: text, from, skip: 0 });
          const what =
            res.affected != null
              ? `${formatCount(res.affected)} row${res.affected === 1 ? "" : "s"} affected`
              : `${formatCount(res.rows.length)} row${res.rows.length === 1 ? "" : "s"}${res.truncated ? " (more not fetched)" : ""}`;
          line = { time: clock(), text: `${first} → ${what} in ${formatCount(res.elapsed_ms)} ms`, ok: true };
          setTab("result");
        } else {
          setOutcome({ kind: "error", error: r.error, at: Date.now() });
          setEditorError({ statementFrom: from, position: r.error.position, message: r.error.message, hint: r.error.hint });
          line = { time: clock(), text: `${first} → ${r.error.message}`, ok: false };
          setTab("result");
        }
      } catch (e) {
        if (id !== runs.current) return;
        const error: QueryError = { message: errorMessage(e), code: null, position: null, hint: null };
        setOutcome({ kind: "error", error, at: Date.now() });
        line = { time: clock(), text: error.message, ok: false };
      }
      setLog((l) => [...l, line]);
    },
    [conn.id, session, manual, prefs.isolation, setOpen],
  );

  const finish = async (action: "commit" | "rollback") => {
    setTxnBusy(true);
    setTxnError(null);
    try {
      await api.consoleTxn(conn.id, session, action, prefs.isolation);
      setOpen(false);
      setLog((l) => [...l, { time: clock(), text: action === "commit" ? "Committed" : "Rolled back", ok: true }]);
    } catch (e) {
      setTxnError(errorMessage(e));
    } finally {
      setTxnBusy(false);
    }
  };

  /** Show another page of the result on screen, by running its statement again. */
  const turn = useCallback(
    async (sql: string, from: number, skip: number) => {
      const id = ++runs.current;
      setTurning(true);
      let next: Outcome;
      try {
        const r = await api.runQuery(conn.id, sql, session, skip);
        next = r.status === "ok" ? { kind: "ok", result: r.result, at: Date.now(), sql, from, skip } : { kind: "error", error: r.error, at: Date.now() };
      } catch (e) {
        next = { kind: "error", error: { message: errorMessage(e), code: null, position: null, hint: null }, at: Date.now() };
      }
      if (id !== runs.current) return;
      setTurning(false);
      setOutcome(next);
    },
    [conn.id, session],
  );

  // The header's Run button runs the statement under the caret, like ⌘↵.
  const runCurrent = useCallback(() => {
    const text = doc.current;
    const span = statementAt(text, text.length);
    if (span) void run(text.slice(span.from, span.to), span.from);
  }, [run]);

  const autoRan = useRef(false);
  useEffect(() => {
    // A ref, not just an empty dependency list: development double-mounts effects.
    if (autoRun && !autoRan.current) {
      autoRan.current = true;
      runCurrent();
    }
    // Once, when the tab is created.
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, []);

  useEffect(() => {
    if (!active) return;
    registerRun(runCurrent);
    return () => registerRun(null);
  }, [active, runCurrent, registerRun]);

  useEffect(() => {
    if (!active) return;
    let rows: string | undefined;
    if (tab === "plan") {
      if (plan.kind === "ok") rows = `${countNodes(plan.plan.root)} plan nodes · Ran ${clock(new Date(plan.at)).slice(0, 5)}`;
    } else if (outcome.kind === "ok") {
      const r = outcome.result;
      rows = r.affected != null ? `${formatCount(r.affected)} rows affected` : `${formatCount(r.rows.length)} rows · ${formatCount(r.elapsed_ms)} ms`;
    }
    onStatus({ rows, column: selected ? describeColumn(selected) : undefined });
  }, [active, onStatus, outcome, selected, tab, plan]);

  // Plans the statement under the caret. Analyze runs it, so the server only allows that for a plain SELECT.
  const explain = useCallback(
    async (analyze: boolean) => {
      const text = doc.current;
      const span = statementAt(text, text.length);
      setTab("plan");
      if (!span) {
        setPlan({ kind: "error", message: "Write a statement to explain." });
        return;
      }
      const sql = text.slice(span.from, span.to);
      setPlan({ kind: "running" });
      try {
        setPlan({ kind: "ok", plan: await api.explainQuery(conn.id, sql, analyze), sql, at: Date.now() });
      } catch (e) {
        setPlan({ kind: "error", message: errorMessage(e) });
      }
    },
    [conn.id],
  );

  const paged = outcome.kind === "ok" && (outcome.skip > 0 || (outcome.result.truncated && outcome.result.pageable)) ? outcome : null;

  const columns = useMemo(() => (outcome.kind === "ok" ? uniqueColumns(outcome.result.columns) : []), [outcome]);

  const onChange = useCallback(
    (text: string) => {
      doc.current = text;
      onSql(text);
    },
    [onSql],
  );

  return (
    <div className="console">
      <div className="console-editor">
        <SqlEditor
          initialDoc={initialSql}
          driver={conn.config.driver}
          schema={conn.schema}
          error={editorError}
          onChange={onChange}
          onRun={run}
        />
      </div>

      {manual && (
        <div className={"txn-bar" + (txn ? " open" : "")} role="status">
          <span>{txn ? "Transaction open: changes are not saved until you commit." : "Manual commit: a transaction starts with your next statement."}</span>
          {txnError && <span className="txn-error">{txnError}</span>}
          <div className="grow" />
          <Button disabled={!txn || txnBusy} onClick={() => void finish("rollback")}>
            Rollback
          </Button>
          <Button variant="primary" disabled={!txn || txnBusy} onClick={() => void finish("commit")}>
            Commit
          </Button>
        </div>
      )}
      <section className="results" aria-label="Results">
        <div className="results-head">
          <div className="segmented" role="tablist" aria-label="Result views">
            <button type="button" role="tab" aria-selected={tab === "result"} className={"seg" + (tab === "result" ? " active" : "")} onClick={() => setTab("result")}>
              Result 1
            </button>
            <button type="button" role="tab" aria-selected={tab === "output"} className={"seg" + (tab === "output" ? " active" : "")} onClick={() => setTab("output")}>
              Output
              {log.some((l) => !l.ok) && <span className="pill-dot" aria-label="has errors" />}
            </button>
            <button type="button" role="tab" aria-selected={tab === "plan"} className={"seg" + (tab === "plan" ? " active" : "")} onClick={() => (plan.kind === "none" ? void explain(false) : setTab("plan"))}>
              Explain plan
            </button>
            <button type="button" role="tab" aria-selected="false" className="seg" onClick={onOpenHistory}>
              History
            </button>
          </div>
          <div className="grow" />
          {paged && tab === "result" && (
            <div className="pager" title="Turning the page runs the query again">
              <button type="button" aria-label="Previous page" disabled={turning || paged.skip === 0} onClick={() => void turn(paged.sql, paged.from, Math.max(0, paged.skip - conn.config.advanced.fetch_size))}>
                <Icon d={PATHS.prev} size={14} />
              </button>
              <span className="pager-text" aria-live="polite">
                {rangeText({ skip: paged.skip, count: paged.result.rows.length, matched: null })}
              </span>
              <button type="button" aria-label="Next page" disabled={turning || !paged.result.truncated} onClick={() => void turn(paged.sql, paged.from, paged.skip + paged.result.rows.length)}>
                <Icon d={PATHS.next} size={14} />
              </button>
            </div>
          )}
          <span className="results-stats" role="status" aria-live="polite">
            {outcome.kind === "running" && "Running…"}
            {outcome.kind === "ok" &&
              (outcome.result.affected != null
                ? `${formatCount(outcome.result.affected)} rows affected · ${formatCount(outcome.result.elapsed_ms)} ms · Done`
                : `${formatCount(outcome.result.rows.length)} rows · ${formatCount(outcome.result.elapsed_ms)} ms · ${outcome.result.truncated && !outcome.result.pageable ? "More rows not fetched" : "Done"}`)}
            {outcome.kind === "error" && <span className="err-text">Failed</span>}
          </span>
          <Button
            type="button"
            disabled={outcome.kind !== "ok" || outcome.result.columns.length === 0}
            title={outcome.kind === "ok" && outcome.result.columns.length > 0 ? undefined : "Run a query that returns rows first"}
            onClick={() => setExporting(true)}
          >
            Export
          </Button>
        </div>

        {tab === "plan" ? (
          <div className="plan-wrap">
            <div className="plan-actions">
              <Button type="button" onClick={() => void explain(false)} disabled={plan.kind === "running"}>
                Explain
              </Button>
              <Button
                type="button"
                onClick={() => void explain(true)}
                disabled={plan.kind === "running" || conn.config.driver === "sqlite"}
                title={conn.config.driver === "sqlite" ? "SQLite cannot time a statement" : "Runs the statement to time it. Only plain SELECTs are allowed."}
              >
                Analyze
              </Button>
            </div>
            {plan.kind === "running" ? (
              <p className="results-empty">Planning…</p>
            ) : plan.kind === "error" ? (
              <div className="banner error plan-error" role="alert">
                {plan.message}
              </div>
            ) : plan.kind === "ok" ? (
              <PlanView plan={plan.plan} sql={plan.sql} driver={conn.config.driver} onOpenInEditor={onOpenInEditor} />
            ) : (
              <p className="results-empty">Choose Explain to see how the database would run the statement under the cursor.</p>
            )}
          </div>
        ) : tab === "output" ? (
          <div className="output-log" role="log" aria-label="Output">
            {log.length === 0 ? (
              <p className="results-empty">Nothing has run yet.</p>
            ) : (
              log.map((l, i) => (
                <div key={i} className={"log-line" + (l.ok ? "" : " bad")}>
                  <span className="log-time">[{l.time}]</span>
                  {!l.ok && <span className="log-pill">error</span>}
                  <span>{l.text}</span>
                </div>
              ))
            )}
          </div>
        ) : outcome.kind === "none" ? (
          <p className="results-empty">Press {runKey} to run the statement under the cursor.</p>
        ) : outcome.kind === "running" ? (
          <div className="results-empty">
            <p>Running…</p>
            {session && (
              <Button type="button" onClick={() => void api.cancelQuery(conn.id, session).catch(() => undefined)}>
                Stop
              </Button>
            )}
          </div>
        ) : outcome.kind === "error" ? (
          <div className="query-error" role="alert">
            <strong>{outcome.error.message}</strong>
            {outcome.error.hint && <span>{outcome.error.hint}</span>}
            {outcome.error.code && <span className="mono-text">Code {outcome.error.code}</span>}
          </div>
        ) : outcome.result.columns.length === 0 ? (
          <div className="query-done" role="status">
            <Icon d={PATHS.check} size={16} width={2.5} />
            {outcome.result.affected != null
              ? `${formatCount(outcome.result.affected)} row${outcome.result.affected === 1 ? "" : "s"} affected`
              : "Statement ran"}
          </div>
        ) : (
          <div className="grid-wrap">
            {outcome.result.rows.length === 0 && <p className="results-empty overlay-note">No rows matched.</p>}
            <DataGrid
              columns={columns}
              rows={outcome.result.rows}
              offset={outcome.skip}
              selectedColumn={selected?.name ?? null}
              onSelectColumn={setSelected}
              resetKey={String(outcome.at)}
            />
            {outcome.result.truncated && !outcome.result.pageable && (
              <p className="trunc-note">Showing the first {formatCount(outcome.result.rows.length)} rows. Only a plain SELECT can be paged, so narrow the query or raise the fetch size under Advanced.</p>
            )}
          </div>
        )}
      </section>
      {confirm && (
        <ConfirmDialog
          title="Run this statement?"
          message={`${confirm.reason} This cannot be undone unless you are inside a transaction.`}
          confirmLabel="Run it"
          onCancel={() => setConfirm(null)}
          onConfirm={() => {
            const c = confirm;
            setConfirm(null);
            void run(c.text, c.from, true);
          }}
        />
      )}
      {exporting && outcome.kind === "ok" && (
        <ExportDialog
          conn={conn}
          source={{ kind: "rows", name: "result", label: paged ? "this page of the result" : "this result", columns: uniqueColumns(outcome.result.columns).map((c) => c.name), rows: outcome.result.rows }}
          onClose={() => setExporting(false)}
        />
      )}
    </div>
  );
}
