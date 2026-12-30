import { useEffect, useMemo, useRef, useState } from "react";
import { formatCount } from "@/lib/grid/format";
import { api, errorMessage, type ColumnInfo, type CompareResult } from "@/lib/api";
import { defaultKey, sharedColumns, shownValue } from "@/lib/db/compareView";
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

type Letter = "A" | "B";
type Kind = CompareResult["rows"][number]["kind"];

function Side({ letter, conns, value, onChange, rows }: { letter: Letter; conns: Conn[]; value: Pick; onChange: (p: Pick) => void; rows: number | null }) {
  const conn = conns.find((c) => c.id === value.connId);
  const schemas = conn?.schema.schemas ?? [];
  const tables = schemas.find((s) => s.name === value.schema)?.tables ?? [];
  return (
    <div className="cmp-side" role="group" aria-label={`Table ${letter}`}>
      <span className={"cmp-tag " + letter.toLowerCase()}>{letter}</span>
      <Select
        aria-label={`${letter} data source`}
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
      {schemas.length > 1 && (
        <Select
          aria-label={`${letter} schema`}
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
      <Select aria-label={`${letter} table`} value={value.table} onChange={(e) => onChange({ ...value, table: e.target.value })}>
        {tables.map((t) => (
          <option key={t.name} value={t.name}>
            {t.name}
          </option>
        ))}
      </Select>
      {rows !== null && <span className="cmp-rows">{formatCount(rows)} rows</span>}
    </div>
  );
}

/** The columns rows are matched on: a button that opens a list of ticks. */
function KeyPicker({ columns, chosen, onToggle }: { columns: ColumnInfo[]; chosen: string[]; onToggle: (name: string) => void }) {
  const [open, setOpen] = useState(false);
  const box = useRef<HTMLDivElement>(null);
  // Not on blur: the Mac's web view does not focus a clicked checkbox, so the list would shut first.
  useEffect(() => {
    if (!open) return;
    const away = (e: MouseEvent) => {
      if (!box.current?.contains(e.target as Node)) setOpen(false);
    };
    window.addEventListener("mousedown", away, true);
    return () => window.removeEventListener("mousedown", away, true);
  }, [open]);
  const ticked = (name: string) => chosen.some((k) => k.toLowerCase() === name.toLowerCase());
  return (
    <div
      className="cmp-key"
      ref={box}
      onKeyDown={(e) => {
        if (e.key === "Escape") setOpen(false);
      }}
    >
      <span className="cmp-label">Match on</span>
      <button type="button" className="cmp-key-button" aria-label={`Match rows on: ${chosen.join(", ") || "nothing"}`} aria-expanded={open} onClick={() => setOpen((o) => !o)}>
        <span className="ellipsis">{chosen.join(", ") || "Choose columns"}</span>
        <Icon d={PATHS.chevron} size={12} width={2.4} />
      </button>
      {open && (
        <div className="cmp-key-list" role="group" aria-label="Match rows on">
          {columns.map((c) => (
            <label key={c.name} className="check">
              <input type="checkbox" checked={ticked(c.name)} onChange={() => onToggle(chosen.find((k) => k.toLowerCase() === c.name.toLowerCase()) ?? c.name)} />
              {c.name}
              {c.primary_key && <span className="dim"> (primary key)</span>}
            </label>
          ))}
          {columns.length === 0 && <span className="dim">The tables share no column names</span>}
        </div>
      )}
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
  const [only, setOnly] = useState<Kind | null>(null);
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
  const same = left.connId === right.connId && left.schema === right.schema && left.table === right.table;

  const run = async () => {
    const mine = ++asked.current;
    setBusy(true);
    setError(null);
    try {
      const found = await api.compareTables({ id: left.connId, schema: left.schema, table: left.table }, { id: right.connId, schema: right.schema, table: right.table }, key, name(left, lconn), name(right, rconn));
      if (mine === asked.current) {
        setResult(found);
        setOnly(null);
      }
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
  const changed = direction === "lr" ? right : left;
  const rows = result?.rows.filter((r) => only === null || r.kind === only) ?? [];
  const skipped = result ? [...result.left_only_columns, ...result.right_only_columns] : [];
  const filters: [Kind | null, string, number][] = result
    ? [
        [null, "All differences", total],
        ["changed", "Changed", result.changed],
        ["only_left", "Only in A", result.only_left],
        ["only_right", "Only in B", result.only_right],
      ]
    : [];

  if (conns.length === 0) {
    return (
      <div className="main-empty">
        <strong>Connect to a data source first</strong>
      </div>
    );
  }

  return (
    <div className="cmp">
      <div className="cmp-bar">
        <h1>Data compare</h1>
        <Side letter="A" conns={conns} value={left} onChange={setLeft} rows={result?.left_rows ?? null} />
        <button type="button" className="icon-btn bordered" aria-label="Swap sides" onClick={swap} disabled={busy}>
          <Icon d={PATHS.compare} size={16} />
        </button>
        <Side letter="B" conns={conns} value={right} onChange={setRight} rows={result?.right_rows ?? null} />
        <KeyPicker columns={shared} chosen={key} onToggle={toggleKey} />
        <Button type="button" variant="primary" className="cmp-run" onClick={() => void run()} disabled={busy || same || key.length === 0 || !left.table || !right.table}>
          {busy ? "Comparing…" : result ? "Compare again" : "Compare"}
        </Button>
      </div>

      {same && <div className="banner error">Pick two different tables.</div>}
      {error && (
        <div className="banner error" role="alert">
          {error}
        </div>
      )}

      {!result && !error && !same && (
        <div className="main-empty">
          <strong>{busy ? "Comparing…" : key.length === 0 ? "Choose what to match rows on" : "Ready to compare"}</strong>
          <span>{key.length === 0 ? "Pick the columns that identify the same row in both tables." : "Pick the two tables, then press Compare."}</span>
        </div>
      )}

      {result && (
        <>
          <div className="cmp-filters">
            {filters.map(([kind, label, n]) => (
              <button key={label} type="button" className={"cmp-filter " + (kind ?? "all")} aria-pressed={only === kind} onClick={() => setOnly(kind)}>
                {label} <b>{formatCount(n)}</b>
              </button>
            ))}
            <span className="cmp-note">{formatCount(result.identical)} rows identical</span>
            {skipped.length > 0 && (
              <span className="cmp-note">
                Compared {result.columns.length} shared columns. Not compared: {skipped.join(", ")}
              </span>
            )}
          </div>

          <div className="cmp-body">
            <div className="cmp-table-wrap">
              {total === 0 ? (
                <div className="main-empty">
                  <strong>No differences</strong>
                  <span>Every row matches on the {result.columns.length} shared columns.</span>
                </div>
              ) : rows.length === 0 ? (
                <div className="main-empty">
                  <strong>None to list</strong>
                  <span>There are none of these among the differences shown. The script still covers them.</span>
                </div>
              ) : (
                <table className="cmp-table">
                  <thead>
                    <tr>
                      <th scope="col">Difference</th>
                      {result.columns.map((c) => (
                        <th key={c} scope="col">
                          {c}
                        </th>
                      ))}
                    </tr>
                  </thead>
                  <tbody>
                    {rows.map((r, i) => (
                      <tr key={i} className={"cmp-row " + r.kind}>
                        <td>
                          <span className={"cmp-tag " + (r.kind === "changed" ? "changed" : r.kind === "only_left" ? "a" : "b")}>
                            {r.kind === "changed" ? "Changed" : r.kind === "only_left" ? "Only in A" : "Only in B"}
                          </span>
                        </td>
                        {result.columns.map((c, ci) => (
                          <td key={c} className={"mono" + (r.differs[ci] ? " cmp-diff" : "")}>
                            {r.kind === "changed" && r.differs[ci] ? (
                              <>
                                <span className="cmp-a">{shownValue(r.left?.[ci] ?? null)}</span>
                                <span className="dim"> → </span>
                                <span className="cmp-b">{shownValue(r.right?.[ci] ?? null)}</span>
                              </>
                            ) : (
                              cell((r.left ?? r.right)?.[ci])
                            )}
                          </td>
                        ))}
                      </tr>
                    ))}
                  </tbody>
                </table>
              )}
            </div>

            {script && total > 0 && (
              <aside className="cmp-script" aria-label="Sync">
                <h2>Sync script</h2>
                <div className="cmp-directions" role="group" aria-label="Direction">
                  <button type="button" className="cmp-filter" aria-pressed={direction === "lr"} onClick={() => setDirection("lr")}>
                    Make B match A
                  </button>
                  <button type="button" className="cmp-filter" aria-pressed={direction === "rl"} onClick={() => setDirection("rl")}>
                    Make A match B
                  </button>
                </div>
                <span className="cmp-note">
                  Changes {scriptConn?.config.name} · {changed.schema}.{changed.table}
                </span>
                <pre className="export-preview cmp-sql" aria-label="Sync script">
                  {script.text}
                </pre>
                <div className="cmp-script-actions">
                  <Button type="button" variant="primary" disabled={!scriptConn} onClick={() => scriptConn && onOpenInEditor(scriptConn, script.text)}>
                    Open in editor
                  </Button>
                  <Button type="button" onClick={() => void copyText(script.text).then((ok) => flashCopy(ok ? "Copied" : "Copy failed"))}>
                    {copied ?? "Copy"}
                  </Button>
                </div>
                <span className="cmp-note">Nothing runs until you open it in a console and run it yourself.</span>
              </aside>
            )}
          </div>

          <div className="cmp-foot">
            Compared {formatCount(result.left_rows)} and {formatCount(result.right_rows)} rows in {(result.elapsed_ms / 1000).toFixed(1)} s
            {total > 0 && ` · Showing ${formatCount(result.shown)} of ${formatCount(total)} differences`}
          </div>
        </>
      )}
    </div>
  );
}
