import type { Conn, Status } from "../lib/types";

export function StatusBar({ conn, status }: { conn: Conn | null; status: Status }) {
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
      {status.column && <span className="mono-text">{status.column}</span>}
    </footer>
  );
}
