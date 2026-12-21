import { Icon, PATHS } from "@/components/common/Icon";

interface Props {
  /** False while a tool window (history, compare) is the open tab. */
  explorerActive: boolean;
  historyActive: boolean;
  onHistory: () => void;
  compareActive: boolean;
  onCompare: (() => void) | null;
}

/** The Database Explorer is always shown; its button lights up unless a tool window is the open tab. */
export function ToolRail({ explorerActive, historyActive, onHistory, compareActive, onCompare }: Props) {
  return (
    <nav className="rail" aria-label="Tool windows">
      <button type="button" className={"rail-btn" + (explorerActive ? " active" : "")} aria-label="Database explorer" aria-pressed={explorerActive} title="Database explorer">
        <Icon d={PATHS.database} size={18} />
      </button>
      <button
        type="button"
        className={"rail-btn" + (compareActive ? " active" : "")}
        aria-label="Data compare"
        aria-pressed={compareActive}
        disabled={!onCompare}
        title={onCompare ? "Data compare" : "Connect to a data source first"}
        onClick={() => onCompare?.()}
      >
        <Icon d={PATHS.compare} size={18} />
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
