import { useEffect, useRef, useState } from "react";
import { Dialog } from "@/components/dialogs/Dialog";
import { Button } from "@/components/common/ui";
import { api, errorMessage, type AiActivity, type AiState, type AiWaiting } from "@/lib/api";
import { shortened, visible } from "@/lib/app/visible";

interface Props {
  state: AiState;
  /** Put a statement in a console, without running it. */
  onOpen: (sourceId: string, sql: string) => void;
  onClose: () => void;
}

const DONE: Record<AiActivity["action"], string> = {
  list_tables: "listed tables",
  describe_table: "described",
  run_query: "query",
  explain_query: "explain plan",
};

const MARK: Record<AiActivity["status"], string> = { running: "Running", ok: "Done", refused: "Refused", failed: "Failed" };

const describe = (a: AiActivity) => [DONE[a.action], a.table && visible(a.table), a.duration_ms !== null && `${a.duration_ms} ms`].filter(Boolean).join(" ");

/** A click meant for something else must not approve a query that has only just appeared. */
const HOLD_MS = 800;

/** One query waiting for an answer. Give it the query's id as its key, so each starts held. */
function Ask({ waiting: w }: { waiting: AiWaiting }) {
  const [held, setHeld] = useState(true);
  const [seen, setSeen] = useState(false);
  const box = useRef<HTMLPreElement>(null);
  // Only a statement whose end has been in view can be allowed.
  const look = () => {
    const el = box.current;
    if (el && el.scrollHeight - el.scrollTop - el.clientHeight <= 4) setSeen(true);
  };
  useEffect(look, []);
  useEffect(() => {
    const timer = setTimeout(() => setHeld(false), HOLD_MS);
    return () => clearTimeout(timer);
  }, []);
  const lines = w.sql.split("\n").length;
  return (
    <section className="ai-ask" aria-label={`Waiting: ${visible(w.source)}`}>
      <p>
        <strong>{visible(w.client)}</strong> wants to run this on <strong>{visible(w.source)}</strong>
        {w.production && <span className="ai-prod">Production</span>}
      </p>
      <pre ref={box} className="ai-sql" data-testid={`ai-sql-${w.id}`} tabIndex={0} onScroll={look}>
        {shortened(w.sql)}
      </pre>
      <p className="dim">
        <span>{lines === 1 ? "1 line" : `${lines} lines`}</span>
        {!seen && <span> · Scroll to the end to allow it.</span>}
      </p>
      <div className="ai-answers">
        <Button onClick={() => void api.aiDecide(w.id, "refuse")}>Refuse</Button>
        {!w.production && (
          <Button disabled={held || !seen} onClick={() => void api.aiDecide(w.id, "session")}>
            Allow until it disconnects
          </Button>
        )}
        <Button variant="primary" disabled={held || !seen} onClick={() => void api.aiDecide(w.id, "once")}>
          Run once
        </Button>
      </div>
    </section>
  );
}

/** The queries waiting for an answer, what assistants have done, and the switch that stops them. */
export function AiPanel({ state, onOpen, onClose }: Props) {
  const { stopped, waiting, activity } = state;
  const [problem, setProblem] = useState<string | null>(null);
  const stop = () => {
    setProblem(null);
    void api.aiStop(!stopped)?.catch((e) => setProblem(errorMessage(e)));
  };
  return (
    <Dialog title="AI activity" onClose={onClose} className="sm">
      <div className="sm-body">
        {waiting.length > 0 && <Ask key={waiting[0].id} waiting={waiting[0]} />}
        {waiting.length > 1 && <p className="dim">{waiting.length - 1} more waiting</p>}
        {activity.length === 0 && waiting.length === 0 && <p className="dim">No assistant has asked for anything since RecordPro opened.</p>}
        {activity.length > 0 && (
          <ul className="ai-log">
            {[...activity].reverse().map((a) => (
              <li key={a.id}>
                <span className={"ai-mark " + a.status}>{MARK[a.status]}</span>
                <time>{new Date(a.at_ms).toLocaleTimeString([], { hour: "2-digit", minute: "2-digit" })}</time>
                <span className="ai-what" title={a.sql ? visible(a.sql) : undefined}>
                  <span>{describe(a)}</span>
                  <span className="dim">
                    {visible(a.client)} on {visible(a.source)}
                  </span>
                </span>
                {a.status === "running" && a.sql !== null && <Button onClick={() => void api.aiCancel(a.id)}>Stop query</Button>}
                {a.sql !== null && <Button onClick={() => onOpen(a.source_id, visible(a.sql!))}>Open</Button>}
              </li>
            ))}
          </ul>
        )}
      </div>
      {problem && (
        <p className="ai-problem" role="alert">
          {problem}
        </p>
      )}
      <div className="dialog-foot">
        {stopped && <span className="set-done">AI access is stopped, also while RecordPro is closed.</span>}
        <Button onClick={stop}>{stopped ? "Turn AI access back on" : "Stop all AI access"}</Button>
      </div>
    </Dialog>
  );
}
