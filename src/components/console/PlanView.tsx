import { useMemo, useState } from "react";
import type { Plan } from "@/lib/api";
import { flattenPlan, formatMs, missingIndexHint } from "@/lib/db/schemaTools";
import { Icon } from "@/components/common/Icon";
import { Button } from "@/components/common/ui";

const fmt = (n: number | null) => (n == null ? "—" : Math.round(n).toLocaleString("en-US"));
const WARN = "M12 3 2 21h20zM12 10v5M12 18h.01";

interface Props {
  plan: Plan;
  /** Sends a statement to a console, for the index suggestion. */
  onOpenInEditor: (sql: string) => void;
  driver: string;
  /** What was planned, shown under the title. */
  sql: string;
}

export function PlanView({ plan, onOpenInEditor, driver, sql }: Props) {
  const [view, setView] = useState<"tree" | "raw">("tree");
  const [selectedPath, setSelectedPath] = useState("0");
  const rows = useMemo(() => flattenPlan(plan.root), [plan.root]);
  const selected = rows.find((r) => r.path === selectedPath) ?? rows[0];
  const hint = selected ? missingIndexHint(selected.node) : null;
  const timed = plan.analyzed;

  const method = driver === "postgres" ? (timed ? "EXPLAIN (ANALYZE, BUFFERS)" : "EXPLAIN") : driver === "mysql" ? (timed ? "EXPLAIN ANALYZE" : "EXPLAIN FORMAT=TREE") : "EXPLAIN QUERY PLAN";
  const stats: [string, string][] = [];
  if (timed) stats.push(["Execution", formatMs(plan.execution_ms)]);
  if (plan.planning_ms != null) stats.push(["Planning", formatMs(plan.planning_ms)]);
  stats.push(...plan.summary);

  const indexName = hint ? `${hint.table}_${hint.columns.join("_")}_idx` : "";
  const indexSql = hint ? `CREATE INDEX${driver === "postgres" ? " CONCURRENTLY" : ""} ${indexName} ON ${hint.table} (${hint.columns.join(", ")});` : null;
  const tiles = selected?.node.extra.filter(([k]) => k !== "Filter") ?? [];
  const filter = selected?.node.extra.find(([k]) => k === "Filter")?.[1];
  const keep = selected?.node.actual_rows ?? selected?.node.est_rows;

  return (
    <div className="plan-view">
      <div className="plan-head">
        <div className="plan-title">
          <h2>Explain plan</h2>
          <span className="dim" title={sql}>
            {sql.replace(/\s+/g, " ").slice(0, 70)} · {method}
          </span>
        </div>
        <div className="plan-stats">
          {stats.map(([k, v]) => (
            <div key={k}>
              <span>{k}</span>
              <span className="mono">{v}</span>
            </div>
          ))}
        </div>
        <div className="segmented plan-seg" role="tablist" aria-label="Plan views">
          <button type="button" role="tab" aria-selected={view === "tree"} className={"seg" + (view === "tree" ? " active" : "")} onClick={() => setView("tree")}>
            Tree
          </button>
          <button type="button" role="tab" aria-selected="false" className="seg" disabled title="The flame graph is not built yet">
            Flame graph
          </button>
          <button type="button" role="tab" aria-selected={view === "raw"} className={"seg" + (view === "raw" ? " active" : "")} onClick={() => setView("raw")}>
            Raw
          </button>
        </div>
      </div>

      {view === "raw" || !plan.root ? (
        <pre className="plan-raw" tabIndex={0}>
          {plan.raw || "The database returned no plan."}
        </pre>
      ) : (
        <div className="plan-body">
          <div className="plan-tablewrap">
            <table className="pt" aria-label="Plan nodes">
              <thead>
                <tr>
                  <th scope="col" style={{ width: "44%" }}>Node</th>
                  <th scope="col" className="r" style={{ width: "12%" }}>Est. rows</th>
                  <th scope="col" className="r" style={{ width: "12%" }}>Actual rows</th>
                  <th scope="col" className="r" style={{ width: "10%" }}>Self time</th>
                  <th scope="col" style={{ width: "22%" }}>Share of total</th>
                </tr>
              </thead>
              <tbody>
                {rows.map((r) => (
                  <tr key={r.path} className={(r.slow ? "slow " : "") + (r.path === selected?.path ? "sel" : "")} onClick={() => setSelectedPath(r.path)} aria-selected={r.path === selected?.path}>
                    <th scope="row">
                      {r.depth > 0 && (
                        <span className="glyph" style={{ paddingLeft: r.depth * 16 }}>
                          {r.last ? "└ " : "├ "}
                        </span>
                      )}
                      <span className="nm">{r.node.label}</span>
                      {r.node.detail && <span className="det"> {r.node.detail}</span>}
                      {r.slow && <span className="slow-flag">slow</span>}
                    </th>
                    <td className="r">{fmt(r.node.est_rows)}</td>
                    <td className="r">{fmt(r.node.actual_rows)}</td>
                    <td className="r">{formatMs(r.node.self_ms)}</td>
                    <td>
                      {r.share == null ? (
                        <span className="dim">—</span>
                      ) : (
                        <div className="bar" role="img" aria-label={`${Math.round(r.share * 100)}% of the total`}>
                          <div style={{ width: `${Math.max(1, Math.min(100, r.share * 100))}%`, background: r.slow ? "var(--k-f5a524)" : r.share < 0.05 ? "var(--k-5c6370)" : "var(--k-7aa2f7)" }} />
                        </div>
                      )}
                    </td>
                  </tr>
                ))}
              </tbody>
            </table>
          </div>

          {selected && (
            <aside className="plan-side" aria-label="Node details">
              <div className="plan-sel">
                <span className="ddl-h">Selected node</span>
                <h3>
                  {selected.node.label}
                  {selected.node.detail ? ` ${selected.node.detail}` : ""}
                </h3>
              </div>
              {tiles.length > 0 && (
                <div className="plan-tiles">
                  {tiles.map(([k, v]) => (
                    <div key={k} className="st-tile">
                      <span>{k}</span>
                      <span className={"mono" + (k === "Rows removed by filter" ? " amber" : "")}>{v}</span>
                    </div>
                  ))}
                </div>
              )}
              {filter && (
                <div className="st-block">
                  <span className="st-label">Filter</span>
                  <code className="st-code">{filter}</code>
                </div>
              )}
              {hint && indexSql && driver !== "sqlite" && (
                <div className="idx-hint">
                  <div className="idx-title">
                    <Icon d={WARN} size={16} /> Missing index
                  </div>
                  <p>
                    This scan reads the whole <b className="mono">{hint.table}</b> table{keep != null ? ` to keep ${fmt(keep)} rows` : ""}. An index on{" "}
                    <code className="mono">{hint.columns.join(", ")}</code> may let it read far fewer.
                  </p>
                  <code className="st-code idx-code">{indexSql}</code>
                  <div className="row-gap">
                    <Button type="button" className="primary-lite" onClick={() => onOpenInEditor(indexSql)}>
                      Open in editor
                    </Button>
                    <Button type="button" className="idx-copy" onClick={() => void navigator.clipboard?.writeText(indexSql)}>
                      Copy
                    </Button>
                  </div>
                </div>
              )}
            </aside>
          )}
        </div>
      )}
    </div>
  );
}
