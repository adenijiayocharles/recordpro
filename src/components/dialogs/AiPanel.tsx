import { Dialog } from "@/components/dialogs/Dialog";
import { Button } from "@/components/common/ui";
import { api, type AiActivity, type AiState } from "@/lib/api";
import { visible } from "@/lib/app/visible";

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

/** The queries waiting for an answer, what assistants have done, and the switch that stops them. */
export function AiPanel({ state, onOpen, onClose }: Props) {
  const { stopped, waiting, activity } = state;
  return (
    <Dialog title="AI activity" onClose={onClose} className="sm">
      <div className="sm-body">
        {waiting.map((w) => (
          <section key={w.id} className="ai-ask" aria-label={`Waiting: ${visible(w.source)}`}>
            <p>
              <strong>{visible(w.client)}</strong> wants to run this on <strong>{visible(w.source)}</strong>
              {w.production && <span className="ai-prod">Production</span>}
            </p>
            <pre className="ai-sql" data-testid={`ai-sql-${w.id}`} tabIndex={0}>
              {visible(w.sql)}
            </pre>
            <div className="ai-answers">
              <Button onClick={() => void api.aiDecide(w.id, "refuse")}>Refuse</Button>
              {!w.production && <Button onClick={() => void api.aiDecide(w.id, "session")}>Allow until it disconnects</Button>}
              <Button variant="primary" onClick={() => void api.aiDecide(w.id, "once")}>
                Run once
              </Button>
            </div>
          </section>
        ))}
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
      <div className="dialog-foot">
        {stopped && <span className="set-done">AI access is stopped, also while RecordPro is closed.</span>}
        <Button onClick={() => void api.aiStop(!stopped)}>{stopped ? "Turn AI access back on" : "Stop all AI access"}</Button>
      </div>
    </Dialog>
  );
}
