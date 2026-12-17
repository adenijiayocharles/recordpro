import { Icon, PATHS } from "./Icon";
import { connDetail, type Conn } from "../lib/types";
import { Button } from "./ui";
import { bindingFor, show } from "../lib/keymap";
import { useSettings } from "../lib/settings";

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
  const keys = useSettings().keys;
  const runKey = show(bindingFor("run", keys));
  const detail = conn ? connDetail(conn.config, conn.sample) : "";
  return (
    <header className="header">
      <Logo />
      {conn && (
        <span className="chip" title={detail}>
          <span className="dot dot-ok" />
          {conn.config.name}
          {conn.config.advanced.production && (
            <span className="prod-badge" title="Marked as production: changes ask first">
              PRODUCTION
            </span>
          )}
          <span className="muted">/ {detail}</span>
        </span>
      )}
      <div className="grow" />
      {onRun && (
        <Button type="button" className="run-btn" variant="primary" onClick={onRun} title={`Run the statement under the cursor (${runKey})`}>
          <Icon d={PATHS.play} size={12} width={2.5} />
          Run
          <kbd>{runKey}</kbd>
        </Button>
      )}
      <button type="button" className="search" disabled title="Search everywhere arrives in phase 5">
        <Icon d={PATHS.search} size={14} />
        <span className="grow">Search tables, columns, files…</span>
        <kbd>⇧⇧</kbd>
      </button>
      <button type="button" className="icon-btn" aria-label="Settings" title={`Settings (${show(bindingFor("settings", keys))})`} onClick={onSettings}>
        <Icon d={PATHS.gear} size={18} />
      </button>
    </header>
  );
}
