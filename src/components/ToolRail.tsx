import { Icon, PATHS } from "./Icon";

interface Props {
  historyActive: boolean;
  onHistory: () => void;
  diagramActive: boolean;
  /** Null when there is no connection to draw. */
  onDiagram: (() => void) | null;
}

/** The Database Explorer is always shown. */
export function ToolRail({ historyActive, onHistory, diagramActive, onDiagram }: Props) {
  return (
    <nav className="rail" aria-label="Tool windows">
      <button type="button" className="rail-btn active" aria-label="Database explorer" aria-pressed="true">
        <Icon d={PATHS.database} size={18} />
      </button>
      <button
        type="button"
        className={"rail-btn" + (diagramActive ? " active" : "")}
        aria-label="Schema diagram"
        aria-pressed={diagramActive}
        disabled={!onDiagram}
        title={onDiagram ? "Schema diagram" : "Connect to a data source first"}
        onClick={() => onDiagram?.()}
      >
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
