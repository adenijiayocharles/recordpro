import type { ColumnInfo } from "@/lib/api";
import { formatCount } from "@/lib/grid/format";
import type { Outcome } from "@/lib/db/queryOutcome";
import { DataGrid } from "@/components/table/DataGrid";
import { Icon, PATHS } from "@/components/common/Icon";
import { Button } from "@/components/common/ui";

interface Props {
  outcome: Outcome;
  /** The result's columns with repeated names made distinct. */
  columns: ColumnInfo[];
  /** The shortcut that runs a statement, shown before anything has run. */
  runKey: string;
  /** Cancels the running statement, or null if it cannot be cancelled. */
  onStop: (() => void) | null;
  selected: ColumnInfo | null;
  onSelect: (c: ColumnInfo | null) => void;
}

/** What the Result tab shows for each state of a run. */
export function QueryOutcomeView({ outcome, columns, runKey, onStop, selected, onSelect }: Props) {
  if (outcome.kind === "none") {
    return <p className="results-empty">Press {runKey} to run the statement under the cursor.</p>;
  }
  if (outcome.kind === "running") {
    return (
      <div className="results-empty">
        <p>Running…</p>
        {onStop && (
          <Button type="button" onClick={onStop}>
            Stop
          </Button>
        )}
      </div>
    );
  }
  if (outcome.kind === "error") {
    return (
      <div className="query-error" role="alert">
        <strong>{outcome.error.message}</strong>
        {outcome.error.hint && <span>{outcome.error.hint}</span>}
        {outcome.error.code && <span className="mono-text">Code {outcome.error.code}</span>}
      </div>
    );
  }
  if (outcome.result.columns.length === 0) {
    return (
      <div className="query-done" role="status">
        <Icon d={PATHS.check} size={16} width={2.5} />
        {outcome.result.affected != null
          ? `${formatCount(outcome.result.affected)} row${outcome.result.affected === 1 ? "" : "s"} affected`
          : "Statement ran"}
      </div>
    );
  }
  return (
      <div className="grid-wrap">
        {outcome.result.rows.length === 0 && <p className="results-empty overlay-note">No rows matched.</p>}
        <DataGrid
          columns={columns}
          rows={outcome.result.rows}
          offset={outcome.skip}
          selectedColumn={selected?.name ?? null}
          onSelectColumn={onSelect}
          resetKey={String(outcome.at)}
        />
        {outcome.result.truncated && !outcome.result.pageable && (
          <p className="trunc-note">Showing the first {formatCount(outcome.result.rows.length)} rows. Only a plain SELECT can be paged, so narrow the query or raise the fetch size under Advanced.</p>
        )}
      </div>
  );
}
