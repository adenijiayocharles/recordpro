import { useEffect, useState, type ReactNode } from "react";
import { api, errorMessage, type Change, type ForeignKey, type TableDetail } from "../lib/api";
import { KINDS, kindOf } from "../lib/columnKind";
import { formatBytes, tokenize } from "../lib/schemaTools";
import { Icon, PATHS } from "./Icon";
import { SqlPreview } from "./SqlPreview";
import type { Conn } from "../lib/types";

interface Props {
  conn: Conn;
  schema: string;
  table: string;
  reloads: number;
  onLoaded: (detail: TableDetail | null) => void;
  pending: Change[];
  pendingSql: string[];
  pendingProblem: string | null;
  onDiscard: () => void;
  /** Row actions queue a change; `null` hides them (views, read-only sources). */
  onAction: ((a: RowAction) => void) | null;
  canChangeType: boolean;
}

export type RowAction = { kind: "rename" | "type" | "drop_column"; column: string } | { kind: "drop_index"; name: string };

const fmt = (n: number) => n.toLocaleString("en-US");

/** Defaults are coloured like the design: text green, numbers orange, calls blue, generated values neutral. */
function DefaultCell({ value, generated }: { value: string | null; generated: string | null }) {
  if (value == null) {
    return generated ? <span className="st-neutral">{generated}</span> : <span className="st-muted">—</span>;
  }
  const cls = /^'/.test(value) ? "st-str" : /^-?[0-9.]+$/.test(value) ? "st-num" : /\(/.test(value) ? "st-call" : "st-neutral";
  return <span className={cls}>{value}</span>;
}

function Tick({ label }: { label: string }) {
  return (
    <span className="st-yes" role="img" aria-label={label}>
      <Icon d={PATHS.check} size={14} width={2.5} />
    </span>
  );
}

function Badge({ k }: { k: string }) {
  return <span className={"st-badge" + (k === "PK" ? " pk" : "")}>{k}</span>;
}

function Section({ id, title, count, children }: { id: string; title: string; count: string; children: ReactNode }) {
  return (
    <section aria-labelledby={id} className="st-section">
      <div className="st-sh">
        <h2 id={id}>{title}</h2>
        <span>{count}</span>
      </div>
      <div className="st-scroll">{children}</div>
    </section>
  );
}

function Code({ text }: { text: string }) {
  return (
    <code className="st-code">
      {text.split("\n").map((line, i) => (
        <div key={i}>
          {tokenize(line).map((t, j) => (
            <span key={j} className={`tk-${t.kind}`}>
              {t.text}
            </span>
          ))}
          {line === "" && " "}
        </div>
      ))}
    </code>
  );
}

function relative(iso: string): string {
  const mins = Math.round((Date.now() - new Date(iso).getTime()) / 60000);
  if (!Number.isFinite(mins)) return iso;
  if (mins < 1) return "just now";
  if (mins < 60) return `${mins} min ago`;
  if (mins < 1440) return `${Math.round(mins / 60)} h ago`;
  return `${Math.round(mins / 1440)} d ago`;
}

export function StructureView({ conn, schema, table, reloads, onLoaded, pending, pendingSql, pendingProblem, onDiscard, onAction, canChangeType }: Props) {
  const [detail, setDetail] = useState<TableDetail | null>(null);
  const [error, setError] = useState<string | null>(null);

  useEffect(() => {
    let current = true;
    setError(null);
    api
      .tableDetail(conn.id, schema, table)
      .then((d) => {
        if (!current) return;
        setDetail(d);
        onLoaded(d);
      })
      .catch((e) => {
        if (!current) return;
        setError(errorMessage(e));
        onLoaded(null);
      });
    return () => {
      current = false;
    };
  }, [conn.id, schema, table, reloads, onLoaded]);

  if (error) {
    return (
      <div className="grid-message error" role="alert">
        <strong>Could not read the structure of {table}</strong>
        <span>{error}</span>
      </div>
    );
  }
  if (!detail) return <p className="results-empty">Reading structure…</p>;

  const { stats } = detail;
  const tiles: [string, string][] = [
    ["Rows (est.)", stats.rows_estimate == null ? "—" : fmt(stats.rows_estimate)],
    ["Total size", formatBytes(stats.total_bytes)],
  ];
  if (stats.owner) tiles.push(["Owner", stats.owner]);
  if (stats.last_analyzed) tiles.push(["Last analyzed", relative(stats.last_analyzed)]);

  return (
    <div className="st-layout">
      <div className="st-main">
        <Section id="st-cols" title="Columns" count={String(detail.columns.length)}>
          <table className="st">
            <thead>
              <tr>
                <th scope="col" className="r" style={{ width: "4%" }}>#</th>
                <th scope="col" style={{ width: "18%" }}>Name</th>
                <th scope="col" style={{ width: "12%" }}>Type</th>
                <th scope="col" className="c" style={{ width: "7%" }}>Not null</th>
                <th scope="col" style={{ width: "17%" }}>Default</th>
                <th scope="col" style={{ width: "9%" }}>Key</th>
                <th scope="col" style={{ width: "30%" }}>Comment</th>
              </tr>
            </thead>
            <tbody>
              {detail.columns.map((c, i) => {
                const k = KINDS[kindOf(c.name, c.data_type)];
                const dropped = pending.some((p) => p.kind === "drop_column" && p.name === c.name);
                const renamed = pending.find((p) => p.kind === "rename_column" && p.from === c.name);
                return (
                  <tr key={c.name} className={"st-row" + (dropped ? " st-drop" : "")}>
                    <th scope="row" className="r idx">{i + 1}</th>
                    <td className="mono name">
                      <span className="st-name">
                        <Icon d={k.path} size={14} color={k.color} />
                        {c.name}
                        {renamed?.kind === "rename_column" && <span className="st-renamed"> → {renamed.to}</span>}
                      </span>
                    </td>
                    <td className="mono type">{c.data_type || "—"}</td>
                    <td className="c">{c.not_null ? <Tick label="Yes" /> : <span className="st-muted">—</span>}</td>
                    <td className="mono">
                      <DefaultCell value={c.default} generated={c.generated} />
                    </td>
                    <td>
                      {c.keys.map((key) => (
                        <Badge key={key} k={key} />
                      ))}
                    </td>
                    <td className="st-comment">
                      {c.comment}
                      {onAction && !dropped && (
                        <span className="st-actions">
                          <button type="button" onClick={() => onAction({ kind: "rename", column: c.name })}>Rename</button>
                          {canChangeType && (
                            <button type="button" onClick={() => onAction({ kind: "type", column: c.name })}>Type</button>
                          )}
                          <button type="button" className="danger" onClick={() => onAction({ kind: "drop_column", column: c.name })}>Drop</button>
                        </span>
                      )}
                    </td>
                  </tr>
                );
              })}
              {pending.flatMap((c, i) =>
                c.kind === "add_column"
                  ? [
                      <tr key={`new-${i}`} className="st-new">
                        <th scope="row" className="r idx">{detail.columns.length + i + 1}</th>
                        <td className="mono name">
                          <span className="st-name">
                            <Icon d={KINDS[kindOf(c.name, c.data_type)].path} size={14} color={KINDS[kindOf(c.name, c.data_type)].color} />
                            {c.name}
                          </span>
                        </td>
                        <td className="mono type">{c.data_type}</td>
                        <td className="c">{c.not_null ? <Tick label="Yes" /> : <span className="st-muted">—</span>}</td>
                        <td className="mono">
                          <DefaultCell value={c.default} generated={null} />
                        </td>
                        <td>{c.key !== "none" && <Badge k={c.key === "primary_key" ? "PK" : c.key === "unique" ? "UQ" : "IDX"} />}</td>
                        <td className="st-comment">{c.comment}</td>
                      </tr>,
                    ]
                  : [],
              )}
            </tbody>
          </table>
        </Section>

        <Section id="st-idx" title="Indexes" count={String(detail.indexes.length)}>
          {detail.indexes.length === 0 ? (
            <p className="st-empty">No indexes.</p>
          ) : (
            <table className="st mono-body">
              <thead>
                <tr>
                  <th scope="col" style={{ width: "30%" }}>Name</th>
                  <th scope="col" style={{ width: "28%" }}>Columns</th>
                  <th scope="col" style={{ width: "12%" }}>Method</th>
                  <th scope="col" className="c" style={{ width: "12%" }}>Unique</th>
                  <th scope="col" className="r" style={{ width: "18%" }}>Size</th>
                </tr>
              </thead>
              <tbody>
                {pending.flatMap((c, i) =>
                  c.kind === "add_index"
                    ? [
                        <tr key={`newix-${i}`} className="st-new">
                          <th scope="row" className="plain">{c.name}</th>
                          <td className="soft">({c.columns.join(", ")})</td>
                          <td className="soft">{c.method ?? "btree"}</td>
                          <td className="c">{c.unique ? <Tick label="Yes" /> : <span className="st-muted">—</span>}</td>
                          <td className="r soft">—</td>
                        </tr>,
                      ]
                    : [],
                )}
                {detail.indexes.map((ix) => {
                  const dropped = pending.some((p) => p.kind === "drop_index" && p.name === ix.name);
                  return (
                  <tr key={ix.name} className={"st-row" + (dropped ? " st-drop" : "")}>
                    <th scope="row" className="plain">{ix.name}</th>
                    <td className="soft">({ix.columns.join(", ")})</td>
                    <td className="soft">{ix.method}</td>
                    <td className="c">{ix.unique ? <Tick label="Yes" /> : <span className="st-muted">—</span>}</td>
                    <td className="r soft">
                      {onAction && !dropped && !ix.primary && (
                        <span className="st-actions">
                          <button type="button" className="danger" onClick={() => onAction({ kind: "drop_index", name: ix.name })}>Drop</button>
                        </span>
                      )}
                      {formatBytes(ix.size_bytes)}
                    </td>
                  </tr>
                  );
                })}
              </tbody>
            </table>
          )}
        </Section>

        <Section id="st-ref" title="Referenced by" count={`${detail.referenced_by.length} foreign key${detail.referenced_by.length === 1 ? "" : "s"}`}>
          {detail.referenced_by.length === 0 ? <p className="st-empty">No other table references this one.</p> : <FkTable rows={detail.referenced_by} />}
        </Section>

        {detail.foreign_keys.length > 0 && (
          <Section id="st-fk" title="References" count={`${detail.foreign_keys.length} foreign key${detail.foreign_keys.length === 1 ? "" : "s"}`}>
            <FkTable rows={detail.foreign_keys} outgoing />
          </Section>
        )}
      </div>

      <aside className="st-aside" aria-label="Table details">
        <div className="st-tiles">
          {tiles.map(([k, v]) => (
            <div key={k} className="st-tile">
              <span>{k}</span>
              <span className="mono">{v}</span>
            </div>
          ))}
        </div>
        {stats.comment && (
          <div className="st-block">
            <span className="st-label">Comment</span>
            <p>{stats.comment}</p>
          </div>
        )}
        <div className="st-block">
          <div className="st-label-row">
            <span className="st-label">Pending change</span>
            <span className="st-pending">{pending.length}</span>
          </div>
          {pendingProblem ? (
            <div className="banner error" role="alert">
              {pendingProblem}
            </div>
          ) : (
            <SqlPreview statements={pendingSql} empty="-- Nothing pending. Use Add column or Add index." />
          )}
          {pending.length > 0 && (
            <button type="button" className="link" onClick={onDiscard}>
              Discard pending changes
            </button>
          )}
        </div>
        {detail.checks.length > 0 && (
          <div className="st-block">
            <span className="st-label">Constraints</span>
            {detail.checks.map((c) => (
              <Code key={c.name} text={`${c.name}\n${c.definition}`} />
            ))}
          </div>
        )}
      </aside>
    </div>
  );
}

function FkTable({ rows, outgoing = false }: { rows: ForeignKey[]; outgoing?: boolean }) {
  return (
    <table className="st mono-body">
      <thead>
        <tr>
          <th scope="col" style={{ width: "30%" }}>Constraint</th>
          <th scope="col" style={{ width: "28%" }}>{outgoing ? "Columns" : "From"}</th>
          <th scope="col" style={{ width: "12%" }}>{outgoing ? "References" : "To"}</th>
          <th scope="col" style={{ width: "30%" }}>On delete / update</th>
        </tr>
      </thead>
      <tbody>
        {rows.map((fk) => (
          <tr key={`${fk.from_table}.${fk.name}`}>
            <th scope="row" className="plain">{fk.name}</th>
            <td className="from">{outgoing ? fk.from_columns.join(", ") : fk.from_columns.map((c) => `${fk.from_table}.${c}`).join(", ")}</td>
            <td className="soft">{outgoing ? `${fk.to_table}(${fk.to_columns.join(", ")})` : fk.to_columns.join(", ")}</td>
            <td className="soft">
              {fk.on_delete} / {fk.on_update}
            </td>
          </tr>
        ))}
      </tbody>
    </table>
  );
}
