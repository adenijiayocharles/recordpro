import { Icon, PATHS } from "./Icon";
import { connDetail, type Conn } from "../lib/types";
import { Button } from "./ui";

export function Logo() {
  return (
    <span className="logo">
      <Icon d={PATHS.database} size={22} color="var(--accent)" />
      RecordPro
    </span>
  );
}

interface Props {
  conn: Conn | null;
  /** Set while a console is showing: runs the statement under its caret. */
  onRun: (() => void) | null;
  onSettings: () => void;
}

/** Search everywhere arrives in a later step, so that box is inert for now. */
export function Header({ conn, onRun, onSettings }: Props) {
  const detail = conn ? connDetail(conn.config, conn.sample) : "";
  return (
    <header className="header">
      <Logo />
      {conn && (
        <span className="chip" title={detail}>
          <span className="dot dot-ok" />
          {conn.config.name}
          <span className="muted">/ {detail}</span>
        </span>
      )}
      <div className="grow" />
      {onRun && (
        <Button type="button" className="run-btn" variant="primary" onClick={onRun} title="Run the statement under the cursor (⌘↵)">
          <Icon d={PATHS.play} size={12} width={2.5} />
          Run
          <kbd>⌘↵</kbd>
        </Button>
      )}
      <button type="button" className="search" disabled title="Search everywhere arrives in phase 5">
        <Icon d={PATHS.search} size={14} />
        <span className="grow">Search tables, columns, files…</span>
        <kbd>⇧⇧</kbd>
      </button>
      <button type="button" className="icon-btn" aria-label="Settings" title="Settings (⌘,)" onClick={onSettings}>
        <Icon d={PATHS.gear} size={18} />
      </button>
    </header>
  );
}
