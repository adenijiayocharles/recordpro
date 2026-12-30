import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import { formatCount } from "@/lib/grid/format";
import { ExportDialog } from "@/components/dialogs/ExportDialog";
import { ConfirmDialog } from "@/components/dialogs/ConfirmDialog";
import { bindingFor, show } from "@/lib/app/keymap";
import { useSettings } from "@/lib/app/settings";
import { QueryOutcomeView } from "@/components/console/QueryOutcomeView";
import { OutputLog, type LogLine } from "@/components/console/OutputLog";
import { uniqueColumns, type Outcome } from "@/lib/db/queryOutcome";
import { Icon, PATHS } from "@/components/common/Icon";
import { SqlEditor, type EditorError, type EditorHandle } from "@/components/console/SqlEditor";
import { PlanView } from "@/components/console/PlanView";
import { api, errorCode, errorMessage, type ColumnInfo, type Plan, type QueryError } from "@/lib/api";
import { describeColumn } from "@/lib/grid/columnKind";
import { splitStatements } from "@/lib/db/sql";
import { rangeText } from "@/lib/db/paging";
import { countNodes } from "@/lib/db/schemaTools";
import type { Conn, Status } from "@/lib/types";
import { Button } from "@/components/common/ui";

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

const clock = (d = new Date()) => d.toTimeString().slice(0, 8);

/** One statement of a script and where it starts in the editor. */
interface Stmt {
  text: string;
  from: number;
}

/** A script past this many statements is refused, so the tab strip and the session stay usable. */
const MAX_STATEMENTS = 50;

const NONE: Outcome = { kind: "none" };

const firstWords = (text: string) => text.trim().split(/\s+/).slice(0, 8).join(" ");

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
  // One entry per statement that ran: a script of several statements gets a result tab for each.
  const [results, setResults] = useState<Outcome[]>([]);
  const [cur, setCur] = useState(0);
  const outcome: Outcome = results[cur] ?? NONE;
  const put = useCallback((i: number, o: Outcome) => setResults((r) => Object.assign([...r], { [i]: o })), []);
  const [editorError, setEditorError] = useState<EditorError | null>(null);
  const [log, setLog] = useState<LogLine[]>([]);
  const [tab, setTab] = useState<"result" | "output" | "plan">("result");
  const [plan, setPlan] = useState<{ kind: "none" } | { kind: "running" } | { kind: "ok"; plan: Plan; sql: string; at: number } | { kind: "error"; message: string }>({ kind: "none" });
  const [selected, setSelected] = useState<ColumnInfo | null>(null);
  const [exporting, setExporting] = useState(false);
  const [turning, setTurning] = useState(false);
  const [confirm, setConfirm] = useState<{ list: Stmt[]; at: number; reason: string } | null>(null);
  const editor = useRef<EditorHandle | null>(null);
  const runs = useRef(0);
  // One thing runs at a time on this console's session: a second would drop the rest of a script.
  const busy = useRef(false);
  const [held, setHeld] = useState(false);
  const [stopError, setStopError] = useState<string | null>(null);
  const idle = useCallback(() => {
    busy.current = false;
    setHeld(false);
    setStopError(null);
  }, []);
  // A closed console sends nothing more: its session is gone, and a new one would have no transaction.
  const gone = useRef(false);
  useEffect(() => {
    gone.current = false;
    return () => {
      gone.current = true;
    };
  }, []);

  /** Run statements in order, each in its own result tab, stopping at the first error. */
  const runStatements = useCallback(
    async (list: Stmt[], start: number, confirmed: boolean) => {
      const id = ++runs.current;
      setTurning(false);
      setEditorError(null);
      setSelected(null);
      setResults((r) => [...r.slice(0, start), { kind: "running" }]);
      setCur(start);
      try {
        // In manual mode the first statement opens a transaction that stays until Commit or Rollback.
        if (manual && !txnRef.current) {
          await api.consoleTxn(conn.id, session, "begin", prefs.isolation);
          if (gone.current) return;
          setOpen(true);
        }
      } catch (e) {
        if (id !== runs.current) return;
        const error: QueryError = { message: errorMessage(e), code: null, position: null, hint: null };
        put(start, { kind: "error", error, at: Date.now() });
        setLog((l) => [...l, { time: clock(), text: error.message, ok: false }]);
        return;
      }
      for (let i = start; i < list.length; i++) {
        const st = list[i];
        if (i > start) put(i, { kind: "running" });
        let line: LogLine;
        let failed = false;
        try {
          const r = await api.runQuery(conn.id, st.text, session, undefined, confirmed && i === start);
          if (gone.current || id !== runs.current) return;
          if (r.status === "error" && r.error.code === "needs_confirm") {
            // Nothing ran. Ask first, then carry on from this statement; the answer covers this one only.
            setResults((all) => all.slice(0, i));
            setCur(Math.max(0, i - 1));
            setConfirm({ list, at: i, reason: r.error.message });
            return;
          }
          if (r.status === "ok") {
            // Typing COMMIT or ROLLBACK yourself ends the transaction too.
            if (txnRef.current && /^\s*(commit|rollback|end|abort)\b/i.test(st.text)) setOpen(false);
            const res = r.result;
            put(i, { kind: "ok", result: res, at: Date.now(), sql: st.text, from: st.from, skip: 0 });
            const what =
              res.affected != null
                ? `${formatCount(res.affected)} row${res.affected === 1 ? "" : "s"} affected`
                : `${formatCount(res.rows.length)} row${res.rows.length === 1 ? "" : "s"}${res.truncated ? " (more not fetched)" : ""}`;
            line = { time: clock(), text: `${firstWords(st.text)} → ${what} in ${formatCount(res.elapsed_ms)} ms`, ok: true };
          } else {
            // The connection took its transaction with it.
            if (r.error.code === "session_lost") setOpen(false);
            failed = true;
            put(i, { kind: "error", error: r.error, at: Date.now() });
            setEditorError({ statementFrom: st.from, position: r.error.position, message: r.error.message, hint: r.error.hint });
            line = { time: clock(), text: `${firstWords(st.text)} → ${r.error.message}`, ok: false };
          }
        } catch (e) {
          if (gone.current || id !== runs.current) return;
          failed = true;
          const error: QueryError = { message: errorMessage(e), code: null, position: null, hint: null };
          put(i, { kind: "error", error, at: Date.now() });
          line = { time: clock(), text: error.message, ok: false };
        }
        setLog((l) => [...l, line]);
        setTab("result");
        // The tab of a failure comes to the front; otherwise the first result stays in view.
        if (failed) {
          setCur(i);
          return;
        }
      }
    },
    [conn.id, session, manual, prefs.isolation, setOpen, put],
  );

  const runList = useCallback(
    async (list: Stmt[], start: number, confirmed: boolean) => {
      if (busy.current) return setHeld(true);
      busy.current = true;
      try {
        await runStatements(list, start, confirmed);
      } finally {
        idle();
      }
    },
    [runStatements, idle],
  );

  /** Run the text: one statement as is, a script one statement at a time. */
  const run = useCallback(
    async (text: string, from: number, confirmed = false) => {
      if (busy.current) return setHeld(true);
      const spans = splitStatements(text);
      if (spans.length > MAX_STATEMENTS) {
        setResults([{ kind: "error", error: { message: `That is ${spans.length} statements; run at most ${MAX_STATEMENTS} at a time.`, code: null, position: null, hint: null }, at: Date.now() }]);
        setCur(0);
        setTab("result");
        return;
      }
      const list: Stmt[] = spans.length > 1 ? spans.map((sp) => ({ text: text.slice(sp.from, sp.to), from: from + sp.from })) : [{ text, from }];
      await runList(list, 0, confirmed);
    },
    [runList],
  );

  const finish = async (action: "commit" | "rollback") => {
    setTxnBusy(true);
    setTxnError(null);
    try {
      await api.consoleTxn(conn.id, session, action, prefs.isolation);
      setOpen(false);
      setLog((l) => [...l, { time: clock(), text: action === "commit" ? "Committed" : "Rolled back", ok: true }]);
    } catch (e) {
      if (errorCode(e) === "session_lost") setOpen(false);
      setTxnError(errorMessage(e));
    } finally {
      setTxnBusy(false);
    }
  };

  /** Show another page of the result on screen, by running its statement again. */
  const turn = useCallback(
    async (sql: string, from: number, skip: number) => {
      if (busy.current) return setHeld(true);
      busy.current = true;
      const id = ++runs.current;
      const at = cur;
      setTurning(true);
      let next: Outcome;
      try {
        const r = await api.runQuery(conn.id, sql, session, skip);
        if (r.status === "error" && r.error.code === "session_lost") setOpen(false);
        next = r.status === "ok" ? { kind: "ok", result: r.result, at: Date.now(), sql, from, skip } : { kind: "error", error: r.error, at: Date.now() };
      } catch (e) {
        next = { kind: "error", error: { message: errorMessage(e), code: null, position: null, hint: null }, at: Date.now() };
      }
      idle();
      if (gone.current || id !== runs.current) return;
      setTurning(false);
      put(at, next);
    },
    [conn.id, session, cur, put, idle, setOpen],
  );

  // The header's Run button runs what ⌘↵ would.
  const runCurrent = useCallback(() => {
    const here = editor.current?.current();
    if (here) void run(here.text, here.from);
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
      const here = editor.current?.current();
      setTab("plan");
      if (!here) {
        setPlan({ kind: "error", message: "Write a statement to explain." });
        return;
      }
      const sql = here.text;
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

  const check = useCallback((statements: string[]) => api.checkSql(conn.id, statements), [conn.id]);

  return (
    <div className="console">
      <div className="console-editor">
        <SqlEditor
          initialDoc={initialSql}
          driver={conn.config.driver}
          schema={conn.schema}
          error={editorError}
          onChange={onSql}
          handle={editor}
          onCheck={check}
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
            {(results.length ? results : [outcome]).map((o, i) => (
              <button
                key={i}
                type="button"
                role="tab"
                aria-selected={tab === "result" && cur === i}
                className={"seg" + (tab === "result" && cur === i ? " active" : "")}
                onClick={() => {
                  setTab("result");
                  setCur(i);
                  setSelected(null);
                }}
              >
                Result {i + 1}
                {o.kind === "error" && <span className="pill-dot" aria-label="failed" />}
              </button>
            ))}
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
            {held && <span className="err-text">Still running: press Stop or wait, then run again. </span>}
            {stopError && <span className="err-text">Could not stop it: {stopError}. </span>}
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
          <OutputLog log={log} />
        ) : (
          <QueryOutcomeView
            outcome={outcome}
            columns={columns}
            runKey={runKey}
            onStop={session ? () => void api.cancelQuery(conn.id, session).catch((e) => setStopError(errorMessage(e))) : null}
            selected={selected}
            onSelect={setSelected}
          />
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
            void runList(c.list, c.at, true);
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
