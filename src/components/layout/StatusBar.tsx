import type { AiState } from "@/lib/api";
import type { Conn, Status, Tab } from "@/lib/types";
import { scopeOf } from "@/lib/app/scope";
import { useUpdate } from "@/lib/app/updater";

interface Props {
  conn: Conn | null;
  /** The open tab, so the bar can name the database it works in. */
  tab?: Tab | null;
  status: Status;
  /** The user clicked "Update available". */
  onInstallUpdate: () => void;
  onRestartUpdate: () => void;
  /** The user clicked "Update failed"; Settings shows the reason. */
  onUpdateProblem: () => void;
  /** What assistants are doing, to say so. */
  ai?: Pick<AiState, "stopped" | "waiting" | "activity">;
  onAi?: () => void;
}

export function StatusBar({ conn, tab, status, onInstallUpdate, onRestartUpdate, onUpdateProblem, ai, onAi }: Props) {
  const update = useUpdate();
  const scope = scopeOf(conn, tab);
  return (
    <footer className="statusbar">
      {conn ? (
        <span className="status-item">
          <span className="dot dot-ok small" />
          Connected · {conn.config.name}
          {scope && <> · <strong className="status-scope">{scope}</strong></>}
        </span>
      ) : (
        <span className="status-item">Not connected</span>
      )}
      {status.rows && <span>{status.rows}</span>}
      <div className="grow" />
      {ai && ai.waiting.length > 0 ? (
        <button type="button" className="status-link warn" onClick={onAi}>
          AI waiting for approval
        </button>
      ) : (
        ai &&
        (ai.stopped || ai.activity.length > 0) && (
          <button type="button" className="status-link" onClick={onAi}>
            {ai.stopped ? "AI access stopped" : "AI activity"}
          </button>
        )
      )}
      {update.phase === "available" && (
        <button type="button" className="status-link" onClick={onInstallUpdate} title="Download the update and restart RecordPro">
          Update {update.version} available
        </button>
      )}
      {update.phase === "downloading" && (
        <span className="status-item" role="status">
          Downloading {update.version}
          {update.total ? ` · ${Math.min(100, Math.round((update.done / update.total) * 100))}%` : "…"}
        </span>
      )}
      {update.phase === "ready" && (
        <button type="button" className="status-link" onClick={onRestartUpdate} title="The update is installed. Restart RecordPro to use it">
          Restart to finish updating to {update.version}
        </button>
      )}
      {update.phase === "installed" && (
        <span className="status-item" role="status">
          Installed {update.version} · restarting…
        </span>
      )}
      {update.phase === "error" && (
        <button type="button" className="status-link warn" onClick={onUpdateProblem} title={update.message}>
          Update failed
        </button>
      )}
      {status.column && <span className="mono-text">{status.column}</span>}
    </footer>
  );
}
