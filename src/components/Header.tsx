import { Icon, PATHS } from "./Icon";
import type { Conn } from "../lib/types";

export function Logo() {
  return (
    <span className="logo">
      <Icon d={PATHS.database} size={22} color="var(--accent)" />
      RecordPro
    </span>
  );
}

/** Search everywhere and Settings arrive in phase 5, so those two are inert for now. */
export function Header({ conn }: { conn: Conn | null }) {
  return (
    <header className="header">
      <Logo />
      {conn && (
        <span className="chip" title={conn.detail}>
          <span className="dot dot-ok" />
          {conn.name}
          <span className="muted">/ {conn.detail}</span>
        </span>
      )}
      <div className="grow" />
      <button type="button" className="search" disabled title="Search everywhere is not built yet">
        <Icon d={PATHS.search} size={14} />
        <span className="grow">Search tables, columns, files…</span>
        <kbd>⇧⇧</kbd>
      </button>
      <button type="button" className="icon-btn" aria-label="Settings" disabled title="Settings is not built yet">
        <Icon d={PATHS.gear} size={18} />
      </button>
    </header>
  );
}
