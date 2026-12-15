import { Icon, PATHS } from "./Icon";

/** Only the Database Explorer exists so far; the other two are placeholders from the design. */
export function ToolRail() {
  return (
    <nav className="rail" aria-label="Tool windows">
      <button type="button" className="rail-btn active" aria-label="Database explorer" aria-pressed="true">
        <Icon d={PATHS.database} size={18} />
      </button>
      <button type="button" className="rail-btn" aria-label="Schema diagram" disabled title="Not built yet">
        <Icon d={PATHS.diagram} size={18} />
      </button>
      <button type="button" className="rail-btn" aria-label="Query history" disabled title="Not built yet">
        <Icon d={PATHS.history} size={18} />
      </button>
    </nav>
  );
}
