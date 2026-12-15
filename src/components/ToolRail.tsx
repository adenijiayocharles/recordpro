import { Icon, PATHS } from "./Icon";

interface Props {
  historyActive: boolean;
  onHistory: () => void;
}

/** The Database Explorer is always shown; the schema diagram arrives in phase 3. */
export function ToolRail({ historyActive, onHistory }: Props) {
  return (
    <nav className="rail" aria-label="Tool windows">
      <button type="button" className="rail-btn active" aria-label="Database explorer" aria-pressed="true">
        <Icon d={PATHS.database} size={18} />
      </button>
      <button type="button" className="rail-btn" aria-label="Schema diagram" disabled title="Arrives in phase 3">
        <Icon d={PATHS.diagram} size={18} />
      </button>
      <button
        type="button"
        className={"rail-btn" + (historyActive ? " active" : "")}
        aria-label="Query history"
        aria-pressed={historyActive}
        title="Query history"
        onClick={onHistory}
      >
        <Icon d={PATHS.history} size={18} />
      </button>
    </nav>
  );
}
