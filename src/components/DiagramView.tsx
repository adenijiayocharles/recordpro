import { useEffect, useMemo, useState } from "react";
import { formatCount } from "../lib/format";
import { api, errorMessage, type ForeignKey } from "../lib/api";
import { CARD_HEAD, ROW_H, columnWidths, layoutDiagram, pathThrough, routeAll, verticalSegments } from "../lib/schemaTools";
import type { Conn, Status } from "../lib/types";
import { Button } from "./ui";

interface Props {
  conn: Conn;
  schema: string;
  /** A table to start selected, when opened from a table's menu. */
  focus?: string;
  active: boolean;
  onStatus: (status: Status) => void;
  onBackToEditor: () => void;
}

const ZOOMS = [0.5, 0.75, 1, 1.25, 1.5];
const MONO = "JetBrains Mono, monospace";

export function DiagramView({ conn, schema, focus, active, onStatus, onBackToEditor }: Props) {
  const [relations, setRelations] = useState<ForeignKey[] | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [selected, setSelected] = useState<string | null>(focus ?? null);
  const [zoom, setZoom] = useState(2);
  const [hover, setHover] = useState<string | null>(null);
  const [facts, setFacts] = useState<{ indexes: number; rows: number | null } | null>(null);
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
  }, [conn.id, schema]);

  // The status bar line for the selected table needs its index count and row estimate.
  useEffect(() => {
    setFacts(null);
    if (!selected) return;
    let current = true;
    api
      .tableDetail(conn.id, schema, selected)
      .then((d) => current && setFacts({ indexes: d.indexes.length, rows: d.stats.rows_estimate }))
      .catch(() => {});
    return () => {
      current = false;
    };
  }, [conn.id, schema, selected]);

  const layout = useMemo(() => (info && relations ? layoutDiagram(info.tables, relations) : null), [info, relations]);
  const sel = selected ? layout?.cards.find((c) => c.name === selected) : null;

  useEffect(() => {
    if (!active) return;
    if (!sel) return onStatus({ rows: layout ? "Click a table to follow its relations." : undefined });
    const cols = sel.rows.length + sel.hidden;
    const parts = [`${cols} columns`];
    if (facts) {
      parts.push(`${facts.indexes} ${facts.indexes === 1 ? "index" : "indexes"}`);
      if (facts.rows != null) parts.push(`${formatCount(facts.rows)} rows (est.)`);
    }
    onStatus({ rows: `Selected: ${sel.name} · ${parts.join(" · ")}` });
  }, [active, onStatus, sel, facts, layout]);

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

  // Route every line first, so each can hop over the vertical pieces of the others.
  const allRoutes = routeAll(layout);
  const routed = layout.edges.map((e, i) => ({ e, route: allRoutes[i] }));
  // Past this many relationships, every line at full strength is just noise:
  // lines are thin and faint until a table is selected, which lights up its own.
  const dense = layout.edges.length > 40;
  const isLit = (e: { from: string; to: string }) => !!selected && (e.from === selected || e.to === selected);
  const edgeKey = (e: { name: string; from: string; to: string }) => `${e.from}>${e.to}>${e.name}`;
  const isHot = (e: { name: string; from: string; to: string }) => hover === edgeKey(e);
  const routes = routed.map(({ e, route }, i) => ({
    e,
    route,
    d: route.points
      ? pathThrough(route.points, !dense || isLit(e) ? routed.flatMap((o, j) => (j === i ? [] : verticalSegments(o.route.points))) : [])
      : route.loop!,
  }));
  const related = new Set(layout.edges.filter((e) => e.from === selected || e.to === selected).flatMap((e) => [e.from, e.to]));
  const title = conn.config.driver === "sqlite" ? conn.config.name : `${conn.schema.database}.${schema}`;
  const keys = layout.edges.length;

  return (
    <div className="diagram">
      <div className="diagram-canvas" onClick={() => setSelected(null)}>
        <div className="diagram-head">
          <h1>{title}</h1>
          <div>
            {info.tables.length} {info.tables.length === 1 ? "table" : "tables"} · {keys} foreign {keys === 1 ? "key" : "keys"}
          </div>
        </div>
        {info.tables.length === 0 ? (
          <p className="results-empty">This schema has no tables.</p>
        ) : (
          <svg width={layout.width * z} height={layout.height * z} viewBox={`0 0 ${layout.width} ${layout.height}`} role="img" aria-label={`Diagram of ${info.tables.length} tables`}>
            <defs>
              <marker id="arrow" viewBox="0 0 10 10" refX="9" refY="5" markerWidth="6" markerHeight="6" orient="auto-start-reverse">
                <path d="M0 0 10 5 0 10z" fill="var(--k-7d8491)" />
              </marker>
            </defs>
            {/* Lit lines are drawn last, so they sit on top of the faint ones. */}
            {routes
              .map((r, i) => ({ ...r, i }))
              .sort((a, b) => Number(isLit(a.e) || isHot(a.e)) - Number(isLit(b.e) || isHot(b.e)))
              .map(({ e, route, d, i }) => {
              const p = { d, lx: route.lx, ly: route.ly };
              const hot = isHot(e);
              const lit = isLit(e) || hot;
              const faint = dense && !lit;
              const opacity = hot ? 1 : hover ? 0.2 : selected ? (lit ? 1 : dense ? 0.06 : 0.3) : faint ? 0.5 : 1;
              return (
                <g key={i} opacity={opacity} onMouseEnter={() => setHover(edgeKey(e))} onMouseLeave={() => setHover(null)}>
                  {/* A wide invisible stroke, so a thin line is easy to hover. */}
                  <path d={p.d} fill="none" stroke="transparent" strokeWidth={12} pointerEvents="stroke" />
                  <path d={p.d} fill="none" stroke={lit ? "var(--k-4c9aff)" : "var(--k-7d8491)"} strokeWidth={hot ? 3 : faint ? 1.25 : 2} strokeLinecap="round" strokeLinejoin="round" markerEnd="url(#arrow)" pointerEvents="none">
                    <title>{`${e.from} → ${e.to} (${e.name})`}</title>
                  </path>
                  {(!faint || hot) && (
                    <text x={p.lx} y={p.ly} fill="var(--k-9aa1ad)" fontSize={13} fontFamily="Inter, sans-serif">
                      n : 1
                    </text>
                  )}
                </g>
              );
            })}
            {layout.cards.map((c) => {
              const isSel = c.name === selected;
              const dim = selected && !isSel && !related.has(c.name);
              // Columns line up inside a card: name, then type, then key tag.
              const { nameW, typeW } = columnWidths(c.rows);
              const toggle = () => setSelected(isSel ? null : c.name);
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
                    toggle();
                  }}
                  onKeyDown={(ev) => (ev.key === "Enter" || ev.key === " ") && (ev.preventDefault(), toggle())}
                  style={{ cursor: "pointer" }}
                >
                  <rect width={c.w} height={c.h} rx={10} fill={isSel ? "var(--k-172033)" : "var(--k-161920)"} stroke={isSel ? "var(--k-4c9aff)" : "var(--k-2e333e)"} />
                  <text x={16} y={28} fill={isSel ? "var(--k-ffffff)" : "var(--k-e6e8ec)"} fontSize={13} fontWeight={700} fontFamily={MONO}>
                    {c.name}
                    {c.view ? " (view)" : ""}
                  </text>
                  {c.rows.map((r, i) => {
                    const y = CARD_HEAD + i * ROW_H + 15;
                    const tag = r.primary_key ? "PK" : r.foreign_key ? "FK" : r.unique ? "UQ" : "";
                    return (
                      <g key={r.name} fontSize={12} fontFamily={MONO}>
                        <text x={16} y={y} fill={r.primary_key ? "var(--k-e0af68)" : r.foreign_key ? "var(--k-7aa2f7)" : "var(--k-c4c9d2)"}>
                          {r.name}
                        </text>
                        <text x={16 + nameW} y={y} fill="var(--k-c4c9d2)">
                          {r.data_type}
                        </text>
                        {tag && (
                          <text x={16 + nameW + typeW} y={y} fill="var(--k-c4c9d2)">
                            {tag}
                          </text>
                        )}
                      </g>
                    );
                  })}
                  {c.hidden > 0 && (
                    <text x={16} y={CARD_HEAD + c.rows.length * ROW_H + 15} fontSize={12} fill="var(--k-9aa1ad)" fontFamily="Inter, sans-serif">
                      + {c.hidden} more columns
                    </text>
                  )}
                </g>
              );
            })}
          </svg>
        )}
      </div>

      <div className="diagram-actions">
        <Button type="button" disabled title="Cards are placed automatically; moving them is not built yet">
          Auto-layout
        </Button>
        <Button type="button" disabled title="Exporting arrives with Export">
          Export SVG
        </Button>
        <Button type="button" className="primary-lite" onClick={onBackToEditor}>
          Back to editor
        </Button>
      </div>

      <div className="legend" aria-label="Legend">
        <b>Legend</b>
        <br />
        <span className="k-pk">PK</span> primary key · <span className="k-fk">FK</span> foreign key · UQ unique
      </div>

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
  );
}
