import { useEffect, useMemo, useRef, useState } from "react";
import { formatCount } from "@/lib/grid/format";
import { api, errorMessage, type ColumnInfo, type CompareResult } from "@/lib/api";
import { changeText, defaultKey, sharedColumns } from "@/lib/db/compareView";
import type { Conn, Status } from "@/lib/types";
import { Icon, PATHS } from "@/components/common/Icon";
import { Button, Select } from "@/components/common/ui";
import { copyText } from "@/lib/app/clipboard";
import { useFlash } from "@/lib/hooks/useFlash";

interface Props {
  conns: Conn[];
  initial?: { connId: string; schema: string; table: string };
  active: boolean;
  onStatus: (status: Status) => void;
  onOpenInEditor: (conn: Conn, sql: string) => void;
}

interface Pick {
  connId: string;
  schema: string;
  table: string;
}

function firstTable(conn: Conn | undefined): { schema: string; table: string } {
  const s = conn?.schema.schemas.find((x) => x.tables.length > 0) ?? conn?.schema.schemas[0];
  return { schema: s?.name ?? "", table: s?.tables[0]?.name ?? "" };
}

function columnsOf(conns: Conn[], p: Pick): ColumnInfo[] {
  return conns.find((c) => c.id === p.connId)?.schema.schemas.find((s) => s.name === p.schema)?.tables.find((t) => t.name === p.table)?.columns ?? [];
}

function Side({ title, conns, value, onChange, rows }: { title: string; conns: Conn[]; value: Pick; onChange: (p: Pick) => void; rows: number | null }) {
  const conn = conns.find((c) => c.id === value.connId);
  const schemas = conn?.schema.schemas ?? [];
  const tables = schemas.find((s) => s.name === value.schema)?.tables ?? [];
  return (
    <div className="cmp-side">
      <span className="export-label">{title}</span>
      <Select
        aria-label={`${title} data source`}
        value={value.connId}
        onChange={(e) => {
          const c = conns.find((x) => x.id === e.target.value);
          onChange({ connId: e.target.value, ...firstTable(c) });
        }}
      >
        {conns.map((c) => (
          <option key={c.id} value={c.id}>
            {c.config.name}
          </option>
        ))}
      </Select>
      <div className="cmp-pair">
        {schemas.length > 1 && (
          <Select
            aria-label={`${title} schema`}
            value={value.schema}
            onChange={(e) => onChange({ ...value, schema: e.target.value, table: schemas.find((s) => s.name === e.target.value)?.tables[0]?.name ?? "" })}
          >
            {schemas.map((s) => (
              <option key={s.name} value={s.name}>
                {s.name}
              </option>
            ))}
          </Select>
        )}
        <Select aria-label={`${title} table`} value={value.table} onChange={(e) => onChange({ ...value, table: e.target.value })}>
          {tables.map((t) => (
            <option key={t.name} value={t.name}>
              {t.name}
            </option>
          ))}
        </Select>
      </div>
      <span className="dim">{rows === null ? " " : `${formatCount(rows)} rows`}</span>
    </div>
  );
}

export function CompareView({ conns, initial, active, onStatus, onOpenInEditor }: Props) {
  const [left, setLeft] = useState<Pick>(() => {
    if (initial) return initial;
    const c = conns[0];
    return { connId: c?.id ?? "", ...firstTable(c) };
  });
  const [right, setRight] = useState<Pick>(() => {
    const c = conns.find((x) => x.id === left.connId) ?? conns[0];
    const t = c?.schema.schemas.find((s) => s.name === left.schema)?.tables.find((x) => x.name !== left.table);
    return { connId: c?.id ?? "", schema: left.schema, table: t?.name ?? left.table };
  });
  const [key, setKey] = useState<string[]>([]);
  const [result, setResult] = useState<CompareResult | null>(null);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [direction, setDirection] = useState<"lr" | "rl">("lr");
  const [copied, flashCopy] = useFlash<"Copied" | "Copy failed">();

  const lcols = columnsOf(conns, left);
  const rcols = columnsOf(conns, right);
  const shared = useMemo(() => sharedColumns(lcols, rcols), [lcols, rcols]);
  // Bumped when the choice changes, so an answer for the old one is dropped.
  const asked = useRef(0);
  const forget = () => {
    asked.current++;
    setBusy(false);
  };
  const sameKey = (a: string[], b: string[]) => a.length === b.length && a.every((x, i) => x === b[i]);

  // Pick a sensible key whenever the tables change, and drop one that no longer fits.
  useEffect(() => {
    const names = new Set(shared.map((c) => c.name.toLowerCase()));
    setKey((k) => {
      const fit = k.filter((n) => names.has(n.toLowerCase()));
      const next = fit.length > 0 && fit.length === k.length ? k : defaultKey(lcols, rcols);
      return sameKey(k, next) ? k : next;
    });
    forget();
    setResult(null);
    setError(null);
    // lcols and rcols are derived from left and right
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [left.connId, left.schema, left.table, right.connId, right.schema, right.table]);

  useEffect(() => {
    if (!active) return;
    onStatus(result ? { rows: `${formatCount(result.changed + result.only_left + result.only_right)} differences` } : {});
  }, [active, result, onStatus]);

  const lconn = conns.find((c) => c.id === left.connId);
  const rconn = conns.find((c) => c.id === right.connId);
  const name = (p: Pick, c?: Conn) => `${c?.config.name ?? p.connId}.${p.table}`;
  // Two tables in one data source need their table names to be told apart.
  const sameSource = left.connId === right.connId;
  const lname = sameSource ? left.table : lconn?.config.name;
  const rname = sameSource ? right.table : rconn?.config.name;
  const same = left.connId === right.connId && left.schema === right.schema && left.table === right.table;

  const run = async () => {
    const mine = ++asked.current;
    setBusy(true);
    setError(null);
    try {
      const found = await api.compareTables({ id: left.connId, schema: left.schema, table: left.table }, { id: right.connId, schema: right.schema, table: right.table }, key, name(left, lconn), name(right, rconn));
      if (mine === asked.current) setResult(found);
    } catch (e) {
      if (mine !== asked.current) return;
      setResult(null);
      setError(errorMessage(e));
    } finally {
      if (mine === asked.current) setBusy(false);
    }
  };

  const swap = () => {
    const l = left;
    setLeft(right);
    setRight(l);
  };

  const script = result ? (direction === "lr" ? result.left_to_right : result.right_to_left) : null;
  const scriptConn = direction === "lr" ? rconn : lconn;
  const total = result ? result.changed + result.only_left + result.only_right : 0;
  const toggleKey = (n: string) => {
    forget();
    setKey((k) => (k.includes(n) ? k.filter((x) => x !== n) : [...k, n]));
  };
  const cell = (v: string | null | undefined) => (v === null || v === undefined ? <span className="null">NULL</span> : v === "" ? <span className="dim">(empty)</span> : v);

  if (conns.length === 0) {
    return (
      <div className="main-empty">
        <strong>Connect to a data source first</strong>
      </div>
    );
  }

  return (
    <div className="cmp">
      <div className="cmp-head">
        <h1>Data compare</h1>
        <div className="grow" />
        <Button type="button" onClick={swap} disabled={busy}>
          Swap sides
        </Button>
        <Button type="button" variant="primary" onClick={() => void run()} disabled={busy || same || key.length === 0 || !left.table || !right.table}>
          {busy ? "Comparing…" : result ? "Compare again" : "Compare"}
        </Button>
      </div>

      <div className="cmp-sides">
        <Side title="Left" conns={conns} value={left} onChange={setLeft} rows={result?.left_rows ?? null} />
        <span className="cmp-arrow" aria-hidden="true">
          <Icon d={PATHS.compare} size={20} />
        </span>
        <Side title="Right" conns={conns} value={right} onChange={setRight} rows={result?.right_rows ?? null} />
        <div className="cmp-key">
          <span className="export-label">Match rows on</span>
          <div className="cmp-key-list" role="group" aria-label="Match rows on">
            {shared.map((c) => (
              <label key={c.name} className="check">
                <input type="checkbox" checked={key.some((k) => k.toLowerCase() === c.name.toLowerCase())} onChange={() => toggleKey(key.find((k) => k.toLowerCase() === c.name.toLowerCase()) ?? c.name)} />
                {c.name}
                {c.primary_key && <span className="dim"> (primary key)</span>}
              </label>
            ))}
            {shared.length === 0 && <span className="dim">The tables share no column names</span>}
          </div>
        </div>
      </div>

      {same && <div className="banner error">Pick two different tables.</div>}
      {error && (
        <div className="banner error" role="alert">
          {error}
        </div>
      )}

      {result && (
        <>
          <div className="cmp-pills">
            <span className="pill grey">{formatCount(result.identical)} identical</span>
            <span className="pill blue">{formatCount(result.changed)} changed</span>
            <span className="pill green">{formatCount(result.only_left)} only in {lname}</span>
            <span className="pill red">{formatCount(result.only_right)} only in {rname}</span>
            {(result.left_only_columns.length > 0 || result.right_only_columns.length > 0) && (
              <span className="dim cmp-cols">
                Compared {result.columns.length} shared columns. Not compared: {[...result.left_only_columns, ...result.right_only_columns].join(", ")}
              </span>
            )}
          </div>

          <div className="cmp-table-wrap">
            {result.rows.length === 0 ? (
              <div className="main-empty">
                <strong>No differences</strong>
                <span>Every row matches on the {result.columns.length} shared columns.</span>
              </div>
            ) : (
              <table className="t cmp-table">
                <thead>
                  <tr>
                    <th scope="col">Diff</th>
                    {result.columns.map((c) => (
                      <th key={c} scope="col">
                        {c}
                      </th>
                    ))}
                  </tr>
                </thead>
                <tbody>
                  {result.rows.map((r, i) => (
                    <tr key={i} className={"cmp-row " + r.kind}>
                      <td>
                        <span className={"pill " + (r.kind === "changed" ? "blue" : r.kind === "only_left" ? "green" : "red")}>
                          {r.kind === "changed" ? "changed" : r.kind === "only_left" ? `only ${lname}` : `only ${rname}`}
                        </span>
                      </td>
                      {result.columns.map((c, ci) => (
                        <td key={c} className={"mono" + (r.differs[ci] ? " cmp-diff" : "")}>
                          {r.kind === "changed" && r.differs[ci] ? changeText(r.left?.[ci] ?? null, r.right?.[ci] ?? null) : cell((r.left ?? r.right)?.[ci])}
                        </td>
                      ))}
                    </tr>
                  ))}
                </tbody>
              </table>
            )}
          </div>

          {script && total > 0 && (
            <div className="cmp-script">
              <div className="cmp-script-head">
                <span className="export-label">Sync script</span>
                <div className="segmented" role="tablist" aria-label="Direction">
                  <button type="button" role="tab" aria-selected={direction === "lr"} className={"seg" + (direction === "lr" ? " active" : "")} onClick={() => setDirection("lr")}>
                    {lname} → {rname}
                  </button>
                  <button type="button" role="tab" aria-selected={direction === "rl"} className={"seg" + (direction === "rl" ? " active" : "")} onClick={() => setDirection("rl")}>
                    {rname} → {lname}
                  </button>
                </div>
                <div className="grow" />
                <Button
                  type="button"
                  onClick={() => void copyText(script.text).then((ok) => flashCopy(ok ? "Copied" : "Copy failed"))}
                >
                  {copied ?? "Copy"}
                </Button>
                <Button type="button" disabled={!scriptConn} onClick={() => scriptConn && onOpenInEditor(scriptConn, script.text)}>
                  Open in editor
                </Button>
              </div>
              <pre className="export-preview cmp-sql" aria-label="Sync script">
                {script.text}
              </pre>
              <p className="dim">This is text only. Nothing runs until you open it in a console and run it yourself.</p>
            </div>
          )}

          <div className="cmp-foot dim">
            Compared {formatCount(result.left_rows)} and {formatCount(result.right_rows)} rows in {(result.elapsed_ms / 1000).toFixed(1)} s
            {total > 0 && ` · Showing ${formatCount(result.shown)} of ${formatCount(total)} differences`}
          </div>
        </>
      )}
    </div>
  );
}
