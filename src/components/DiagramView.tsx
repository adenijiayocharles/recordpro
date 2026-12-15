import { useEffect, useMemo, useState } from "react";
import { api, errorMessage, type ForeignKey } from "../lib/api";
import { CARD_HEAD, ROW_H, edgePath, layoutDiagram } from "../lib/schemaTools";
import type { Conn } from "../lib/types";

interface Props {
  conn: Conn;
  schema: string;
  /** A table to start selected, when opened from a table's menu. */
  focus?: string;
  reloads?: number;
}

const ZOOMS = [0.5, 0.75, 1, 1.25, 1.5];

export function DiagramView({ conn, schema, focus, reloads = 0 }: Props) {
  const [relations, setRelations] = useState<ForeignKey[] | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [selected, setSelected] = useState<string | null>(focus ?? null);
  const [zoom, setZoom] = useState(2);
  const [nonce, setNonce] = useState(0);
  const info = conn.schema.schemas.find((s) => s.name === schema);

  useEffect(() => {
    let current = true;
    setError(null);
    api
      .schemaRelations(conn.id, schema)
      .then((r) => current && setRelations(r))
      .catch((e) => current && setError(errorMessage(e)));
    return () => {
      current = false;
    };
  }, [conn.id, schema, reloads, nonce]);

  const layout = useMemo(() => (info && relations ? layoutDiagram(info.tables, relations) : null), [info, relations]);
  const z = ZOOMS[zoom];

  if (!info) return <p className="results-empty">{schema} is no longer in this connection.</p>;
  if (error) {
    return (
      <div className="grid-message error" role="alert">
        <strong>Could not read the relations of {schema}</strong>
        <span>{error}</span>
      </div>
    );
  }
  if (!layout) return <p className="results-empty">Reading relations…</p>;

  const byName = new Map(layout.cards.map((c) => [c.name, c]));
  const sel = selected ? byName.get(selected) : null;
  const related = new Set(layout.edges.filter((e) => e.from === selected || e.to === selected).flatMap((e) => [e.from, e.to]));

  return (
    <div className="diagram">
      <div className="diagram-bar">
        <h1 className="table-title">
          {conn.config.driver === "sqlite" ? conn.config.name : `${conn.schema.database}.${schema}`}
        </h1>
        <span className="dim">
          {info.tables.length} {info.tables.length === 1 ? "table" : "tables"} · {layout.edges.length} foreign {layout.edges.length === 1 ? "key" : "keys"}
        </span>
        <div className="grow" />
        <button type="button" className="btn small" onClick={() => setNonce((n) => n + 1)}>
          Refresh
        </button>
        <button type="button" className="btn small" disabled title="Exporting arrives with Export">
          Export SVG
        </button>
        <div className="zoom" role="group" aria-label="Zoom">
          <button type="button" aria-label="Zoom out" disabled={zoom === 0} onClick={() => setZoom((v) => v - 1)}>
            −
          </button>
          <span aria-live="polite">{Math.round(z * 100)}%</span>
          <button type="button" aria-label="Zoom in" disabled={zoom === ZOOMS.length - 1} onClick={() => setZoom((v) => v + 1)}>
            +
          </button>
        </div>
      </div>

      <div className="diagram-stage">
      <div className="diagram-canvas" onClick={() => setSelected(null)}>
        {info.tables.length === 0 ? (
          <p className="results-empty">This schema has no tables.</p>
        ) : (
          <svg width={layout.width * z} height={layout.height * z} viewBox={`0 0 ${layout.width} ${layout.height}`} role="img" aria-label={`Diagram of ${info.tables.length} tables`}>
            <defs>
              <marker id="arrow" viewBox="0 0 10 10" refX="9" refY="5" markerWidth="8" markerHeight="8" orient="auto-start-reverse">
                <path d="M0 0 10 5 0 10z" fill="#7d8491" />
              </marker>
            </defs>
            {layout.edges.map((e, i) => {
              const a = byName.get(e.from)!;
              const b = byName.get(e.to)!;
              const p = edgePath(a, b, e.fromY, e.toY);
              const lit = selected && (e.from === selected || e.to === selected);
              return (
                <g key={i} opacity={selected && !lit ? 0.3 : 1}>
                  <path d={p.d} fill="none" stroke={lit ? "#4c9aff" : "#7d8491"} strokeWidth={2} markerEnd="url(#arrow)" />
                  <text x={p.lx} y={p.ly} fill="#9aa1ad" fontSize={11} fontFamily="JetBrains Mono, monospace">
                    n : 1
                  </text>
                </g>
              );
            })}
            {layout.cards.map((c) => {
              const isSel = c.name === selected;
              const dim = selected && !isSel && !related.has(c.name);
              return (
                <g
                  key={c.name}
                  transform={`translate(${c.x} ${c.y})`}
                  opacity={dim ? 0.45 : 1}
                  tabIndex={0}
                  role="button"
                  aria-pressed={isSel}
                  aria-label={`${c.name}, ${c.rows.length + c.hidden} columns`}
                  onClick={(ev) => {
                    ev.stopPropagation();
                    setSelected(isSel ? null : c.name);
                  }}
                  onKeyDown={(ev) => (ev.key === "Enter" || ev.key === " ") && (ev.preventDefault(), setSelected(isSel ? null : c.name))}
                  style={{ cursor: "pointer" }}
                >
                  <rect width={c.w} height={c.h} rx={10} fill={isSel ? "#172033" : "#161920"} stroke={isSel ? "#4c9aff" : "#2e333e"} strokeWidth={isSel ? 1.5 : 1} />
                  <text x={14} y={23} fill="#e6e8ec" fontSize={13} fontWeight={600} fontFamily="Inter, sans-serif">
                    {c.name}
                    {c.view ? "  (view)" : ""}
                  </text>
                  <line x1={0} x2={c.w} y1={CARD_HEAD - 2} y2={CARD_HEAD - 2} stroke="#262a33" />
                  {c.rows.map((r, i) => {
                    const y = CARD_HEAD + i * ROW_H + 15;
                    const tag = r.primary_key ? "PK" : r.foreign_key ? "FK" : r.unique ? "UQ" : "";
                    return (
                      <g key={r.name}>
                        <text x={14} y={y} fontSize={12} fontFamily="JetBrains Mono, monospace" fill={r.primary_key ? "#e0af68" : r.foreign_key ? "#7aa2f7" : "#c4c9d2"}>
                          {r.name.length > 17 ? r.name.slice(0, 16) + "…" : r.name}
                        </text>
                        <text x={c.w - 44} y={y} fontSize={11} fontFamily="JetBrains Mono, monospace" fill="#9aa1ad" textAnchor="end">
                          {r.data_type.length > 12 ? r.data_type.slice(0, 11) + "…" : r.data_type}
                        </text>
                        {tag && (
                          <text x={c.w - 14} y={y} fontSize={10} fontWeight={600} textAnchor="end" fontFamily="JetBrains Mono, monospace" fill={tag === "PK" ? "#e0af68" : tag === "FK" ? "#7aa2f7" : "#9ece6a"}>
                            {tag}
                          </text>
                        )}
                      </g>
                    );
                  })}
                  {c.hidden > 0 && (
                    <text x={14} y={CARD_HEAD + c.rows.length * ROW_H + 15} fontSize={11} fill="#9aa1ad" fontFamily="Inter, sans-serif">
                      + {c.hidden} more columns
                    </text>
                  )}
                </g>
              );
            })}
          </svg>
        )}
      </div>
        <div className="legend" aria-label="Legend">
          <span><b className="k-pk">PK</b> primary key</span>
          <span><b className="k-fk">FK</b> foreign key</span>
          <span><b className="k-uq">UQ</b> unique</span>
        </div>
      </div>

      <div className="diagram-foot" role="status">
        {sel ? `Selected: ${sel.name} · ${sel.rows.length + sel.hidden} columns` : "Click a table to follow its relations."}
      </div>
    </div>
  );
}
