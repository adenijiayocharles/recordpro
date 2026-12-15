import { useMemo, useState } from "react";
import type { Plan, PlanNode } from "../lib/api";
import { flattenPlan, formatMs, missingIndexHint } from "../lib/schemaTools";
import { Icon, PATHS } from "./Icon";

const fmt = (n: number | null) => (n == null ? "—" : Math.round(n).toLocaleString("en-US"));

interface Props {
  plan: Plan;
  /** Sends a statement to a console, for the index suggestion. */
  onOpenInEditor: (sql: string) => void;
  driver: string;
}

export function PlanView({ plan, onOpenInEditor, driver }: Props) {
  const [view, setView] = useState<"tree" | "raw">("tree");
  const [collapsed, setCollapsed] = useState<Set<string>>(new Set());
  const [selectedPath, setSelectedPath] = useState("0");
  const rows = useMemo(() => flattenPlan(plan.root, collapsed), [plan.root, collapsed]);
  const selected = rows.find((r) => r.path === selectedPath) ?? rows[0];
  const hint = selected ? missingIndexHint(selected.node) : null;
  const timed = plan.analyzed;

  const toggle = (path: string) =>
    setCollapsed((s) => {
      const n = new Set(s);
      if (!n.delete(path)) n.add(path);
      return n;
    });

  const indexSql = hint ? `CREATE INDEX idx_${hint.table}_${hint.columns.join("_")} ON ${hint.table} (${hint.columns.join(", ")});` : null;
  const stats: [string, string][] = [];
  if (timed) stats.push(["Execution", formatMs(plan.execution_ms)]);
  if (plan.planning_ms != null) stats.push(["Planning", formatMs(plan.planning_ms)]);
  stats.push(...plan.summary);

  return (
    <div className="plan-view">
      <div className="plan-head">
        <div className="segmented" role="tablist" aria-label="Plan views">
          {(["tree", "raw"] as const).map((v) => (
            <button key={v} type="button" role="tab" aria-selected={view === v} className={"seg" + (view === v ? " active" : "")} onClick={() => setView(v)}>
              {v === "tree" ? "Tree" : "Raw"}
            </button>
          ))}
        </div>
        <span className="dim small-text">{timed ? "Timed: the statement was run" : "Estimates only: the statement was not run"}</span>
        <div className="grow" />
        {stats.map(([k, v]) => (
          <span key={k} className="plan-stat">
            <span className="dim">{k}</span> <strong>{v}</strong>
          </span>
        ))}
      </div>

      {view === "raw" || !plan.root ? (
        <pre className="plan-raw" tabIndex={0}>
          {plan.raw || "The database returned no plan."}
        </pre>
      ) : (
        <div className="plan-body">
          <table className="info-table plan-table" role="treegrid" aria-label="Plan nodes">
            <thead>
              <tr>
                <th>Node</th>
                <th className="num">Est. rows</th>
                <th className="num">Actual rows</th>
                <th className="num">Self time</th>
                <th className="num">Share</th>
              </tr>
            </thead>
            <tbody>
              {rows.map((r) => {
                const has = r.node.children.length > 0;
                return (
                  <tr key={r.path} className={r.path === selected?.path ? "selected" : ""} onClick={() => setSelectedPath(r.path)} aria-selected={r.path === selected?.path} aria-level={r.depth + 1}>
                    <td style={{ paddingLeft: 12 + r.depth * 18 }}>
                      {has ? (
                        <button type="button" className="twisty" aria-label={collapsed.has(r.path) ? "Expand" : "Collapse"} aria-expanded={!collapsed.has(r.path)} onClick={(e) => { e.stopPropagation(); toggle(r.path); }}>
                          <Icon d={PATHS.chevron} size={11} width={2.5} />
                        </button>
                      ) : (
                        <span className="twisty-gap" />
                      )}
                      <span className="strong">{r.node.label}</span>
                      {r.node.detail && <span className="dim"> {r.node.detail}</span>}
                      {r.slow && <span className="slow-flag">slow</span>}
                    </td>
                    <td className="num mono">{fmt(r.node.est_rows)}</td>
                    <td className="num mono">{fmt(r.node.actual_rows)}</td>
                    <td className="num mono">{formatMs(r.node.self_ms)}</td>
                    <td className="num share">
                      {r.share == null ? (
                        <span className="dim">—</span>
                      ) : (
                        <>
                          <span className="bar" aria-hidden="true">
                            <span style={{ width: `${Math.min(100, r.share * 100)}%` }} className={r.slow ? "hot" : ""} />
                          </span>
                          {Math.round(r.share * 100)}%
                        </>
                      )}
                    </td>
                  </tr>
                );
              })}
            </tbody>
          </table>

          {selected && (
            <aside className="plan-side" aria-label="Selected node">
              <h3 className="section-h">{selected.node.label}</h3>
              {selected.node.detail && <p className="mono small-text">{selected.node.detail}</p>}
              <dl className="facts stacked">
                {selected.node.extra.map(([k, v]) => (
                  <div key={k}>
                    <dt>{k}</dt>
                    <dd className="mono">{v}</dd>
                  </div>
                ))}
              </dl>
              {hint && indexSql && driver !== "sqlite" && (
                <div className="banner notice-box">
                  <strong>Missing index?</strong>
                  <span>This scan read the whole table and threw most rows away. An index on the filtered columns may help.</span>
                  <code className="mono">{indexSql}</code>
                  <div className="row-gap">
                    <button type="button" className="btn small" onClick={() => onOpenInEditor(indexSql)}>
                      Open in editor
                    </button>
                    <button type="button" className="btn small" onClick={() => void navigator.clipboard?.writeText(indexSql)}>
                      Copy
                    </button>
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

export type { PlanNode };
