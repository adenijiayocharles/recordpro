import { useEffect, useState } from "react";
import { api, errorMessage, type ForeignKey, type TableDetail } from "../lib/api";
import { formatBytes } from "../lib/schemaTools";
import type { Conn } from "../lib/types";

interface Props {
  conn: Conn;
  schema: string;
  table: string;
  reloads: number;
  onLoaded: (detail: TableDetail | null) => void;
}

const fmt = (n: number) => n.toLocaleString("en-US");

function KeyTag({ k }: { k: string }) {
  return <span className={`key-tag key-${k.toLowerCase()}`}>{k}</span>;
}

function fkText(fk: ForeignKey, side: "from" | "to") {
  return side === "from" ? `${fk.from_table}(${fk.from_columns.join(", ")})` : `${fk.to_table}(${fk.to_columns.join(", ")})`;
}

export function StructureView({ conn, schema, table, reloads, onLoaded }: Props) {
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
  const facts: [string, string][] = [
    ["Rows (est.)", stats.rows_estimate == null ? "—" : fmt(stats.rows_estimate)],
    ["Total size", formatBytes(stats.total_bytes)],
  ];
  if (stats.owner) facts.push(["Owner", stats.owner]);
  if (stats.last_analyzed) facts.push(["Last analyzed", new Date(stats.last_analyzed).toLocaleString()]);
  if (stats.comment) facts.push(["Comment", stats.comment]);

  return (
    <div className="structure">
      <section aria-labelledby="st-cols">
        <h2 id="st-cols" className="section-h">
          Columns <span className="count">{detail.columns.length}</span>
        </h2>
        <table className="info-table">
          <thead>
            <tr>
              <th className="num">#</th>
              <th>Name</th>
              <th>Type</th>
              <th>Not null</th>
              <th>Default</th>
              <th>Key</th>
              <th>Comment</th>
            </tr>
          </thead>
          <tbody>
            {detail.columns.map((c, i) => (
              <tr key={c.name}>
                <td className="num dim">{i + 1}</td>
                <td className="mono strong">{c.name}</td>
                <td className="mono type">{c.data_type || "—"}</td>
                <td>{c.not_null ? "yes" : <span className="dim">no</span>}</td>
                <td className="mono">
                  {c.default ?? (c.generated ? <span className="dim">{c.generated}</span> : <span className="dim">—</span>)}
                </td>
                <td className="keys">{c.keys.map((k) => <KeyTag key={k} k={k} />)}</td>
                <td className="dim">{c.comment ?? ""}</td>
              </tr>
            ))}
          </tbody>
        </table>
      </section>

      <section aria-labelledby="st-idx">
        <h2 id="st-idx" className="section-h">
          Indexes <span className="count">{detail.indexes.length}</span>
        </h2>
        {detail.indexes.length === 0 ? (
          <p className="dim pad">No indexes.</p>
        ) : (
          <table className="info-table">
            <thead>
              <tr>
                <th>Name</th>
                <th>Columns</th>
                <th>Method</th>
                <th>Unique</th>
                <th className="num">Size</th>
              </tr>
            </thead>
            <tbody>
              {detail.indexes.map((ix) => (
                <tr key={ix.name}>
                  <td className="mono strong">
                    {ix.name} {ix.primary && <KeyTag k="PK" />}
                  </td>
                  <td className="mono">{ix.columns.join(", ")}</td>
                  <td className="mono">{ix.method}</td>
                  <td>{ix.unique ? "yes" : <span className="dim">no</span>}</td>
                  <td className="num">{formatBytes(ix.size_bytes)}</td>
                </tr>
              ))}
            </tbody>
          </table>
        )}
      </section>

      <section aria-labelledby="st-fk">
        <h2 id="st-fk" className="section-h">
          Foreign keys <span className="count">{detail.foreign_keys.length}</span>
        </h2>
        {detail.foreign_keys.length === 0 ? <p className="dim pad">This table does not reference another table.</p> : <FkTable rows={detail.foreign_keys} show="to" />}
      </section>

      <section aria-labelledby="st-ref">
        <h2 id="st-ref" className="section-h">
          Referenced by <span className="count">{detail.referenced_by.length}</span>
        </h2>
        {detail.referenced_by.length === 0 ? <p className="dim pad">No other table references this one.</p> : <FkTable rows={detail.referenced_by} show="from" />}
      </section>

      {detail.checks.length > 0 && (
        <section aria-labelledby="st-chk">
          <h2 id="st-chk" className="section-h">
            Constraints <span className="count">{detail.checks.length}</span>
          </h2>
          <table className="info-table">
            <tbody>
              {detail.checks.map((c) => (
                <tr key={c.name}>
                  <td className="mono strong">{c.name}</td>
                  <td className="mono">{c.definition}</td>
                </tr>
              ))}
            </tbody>
          </table>
        </section>
      )}

      <section aria-labelledby="st-meta">
        <h2 id="st-meta" className="section-h">
          Details
        </h2>
        <dl className="facts">
          {facts.map(([k, v]) => (
            <div key={k}>
              <dt>{k}</dt>
              <dd>{v}</dd>
            </div>
          ))}
        </dl>
      </section>
    </div>
  );
}

function FkTable({ rows, show }: { rows: ForeignKey[]; show: "from" | "to" }) {
  return (
    <table className="info-table">
      <thead>
        <tr>
          <th>Constraint</th>
          <th>{show === "to" ? "Columns" : "From"}</th>
          <th>{show === "to" ? "References" : "To"}</th>
          <th>On delete</th>
          <th>On update</th>
        </tr>
      </thead>
      <tbody>
        {rows.map((fk) => (
          <tr key={`${fk.from_table}.${fk.name}`}>
            <td className="mono strong">{fk.name}</td>
            <td className="mono">{show === "to" ? fk.from_columns.join(", ") : fkText(fk, "from")}</td>
            <td className="mono">{show === "to" ? fkText(fk, "to") : fk.to_columns.join(", ")}</td>
            <td className="mono">{fk.on_delete}</td>
            <td className="mono">{fk.on_update}</td>
          </tr>
        ))}
      </tbody>
    </table>
  );
}
