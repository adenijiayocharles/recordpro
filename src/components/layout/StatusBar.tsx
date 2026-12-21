import type { Conn, Status } from "@/lib/types";
import { useUpdate } from "@/lib/app/updater";

interface Props {
  conn: Conn | null;
  status: Status;
  /** The user clicked "Update available". */
  onInstallUpdate: () => void;
  /** The user clicked "Update failed"; Settings shows the reason. */
  onUpdateProblem: () => void;
}

export function StatusBar({ conn, status, onInstallUpdate, onUpdateProblem }: Props) {
  const update = useUpdate();
  return (
    <footer className="statusbar">
      {conn ? (
        <span className="status-item">
          <span className="dot dot-ok small" />
          Connected · {conn.config.name}
        </span>
      ) : (
        <span className="status-item">Not connected</span>
      )}
      {status.rows && <span>{status.rows}</span>}
      <div className="grow" />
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
      {update.phase === "error" && (
        <button type="button" className="status-link warn" onClick={onUpdateProblem} title={update.message}>
          Update failed
        </button>
      )}
      {status.column && <span className="mono-text">{status.column}</span>}
    </footer>
  );
}
