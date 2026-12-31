import { useMemo, useState } from "react";
import { Button } from "@/components/common/ui";
import { DataGrid } from "@/components/table/DataGrid";
import type { ColumnInfo, QueryResult, RoutineRun } from "@/lib/api";
import { uniqueColumns } from "@/lib/db/queryOutcome";
import { formatCount } from "@/lib/grid/format";

export type Running = { kind: "running" } | { kind: "done"; run: RoutineRun; at: number };

/** What a run of a routine gave back: a tab for each result, and one for its output values. */
export function RoutineResults({ state, onStop }: { state: Running; onStop: () => void }) {
  if (state.kind === "running") {
    return (
      <div className="results-empty">
        <p>Running…</p>
        <Button onClick={onStop}>Stop</Button>
      </div>
    );
  }
  return <Finished key={state.at} run={state.run} at={state.at} />;
}

function Finished({ run, at }: { run: RoutineRun; at: number }) {
  const tabs: { label: string; result: QueryResult }[] = [
    ...run.results.map((result, i) => ({ label: `Result ${i + 1}`, result })),
    ...(run.output ? [{ label: "Output", result: run.output }] : []),
  ];
  const [tab, setTab] = useState(0);
  const [selected, setSelected] = useState<ColumnInfo | null>(null);
  const shown = tabs[tab]?.result;
  const columns = useMemo(() => (shown ? uniqueColumns(shown.columns) : []), [shown]);

  return (
    <>
      {run.error && (
        <div className="query-error" role="alert">
          <strong>{run.error.message}</strong>
          {run.error.code && <span className="mono-text">Code {run.error.code}</span>}
        </div>
      )}
      {tabs.length > 0 && (
        <div className="results-head">
          <div className="segmented" role="tablist" aria-label="Results">
            {tabs.map((t, i) => (
              <button key={t.label} type="button" role="tab" aria-selected={i === tab} className={"seg" + (i === tab ? " active" : "")} onClick={() => (setTab(i), setSelected(null))}>
                {t.label}
              </button>
            ))}
          </div>
          {run.more_results && <span className="results-stats">Only the first {formatCount(run.results.length)} results are shown</span>}
        </div>
      )}
      {!run.error && tabs.length === 0 && (
        <div className="query-done" role="status">
          Ran. It returned no rows.
        </div>
      )}
      {shown && (
        <div className="grid-wrap">
          <DataGrid columns={columns} rows={shown.rows} offset={0} selectedColumn={selected?.name ?? null} onSelectColumn={setSelected} resetKey={`${at}/${tab}`} />
          {shown.truncated && <p className="trunc-note">Showing the first {formatCount(shown.rows.length)} rows.</p>}
        </div>
      )}
    </>
  );
}
