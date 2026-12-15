import { useEffect, useId, useMemo, useRef, useState } from "react";
import { api, errorMessage, type ApplyReport, type Change, type Planned } from "../lib/api";
import { badge, summarize } from "../lib/changes";
import { Icon, PATHS } from "./Icon";
import { SqlPreview } from "./SqlPreview";
import type { Conn } from "../lib/types";

interface Props {
  conn: Conn;
  schema: string;
  table: string;
  changes: Change[];
  onBack: () => void;
  /** Called after any attempt, with the changes that are now in the database. */
  onApplied: (applied: Change[]) => void;
}

const WARN = "M12 3 2 20h20zM12 10v4M12 17h.01";

export function ReviewChangesDialog({ conn, schema, table, changes, onBack, onApplied }: Props) {
  const driver = conn.config.driver;
  const titleId = useId();
  // Left-out changes are tracked by identity, so the list can shrink after a partial apply.
  const [excluded, setExcluded] = useState<Set<Change>>(new Set());
  const included = (c: Change) => !excluded.has(c);
  const [oneTx, setOneTx] = useState(driver !== "mysql");
  const [planned, setPlanned] = useState<Planned[]>([]);
  const [problem, setProblem] = useState<string | null>(null);
  const [applying, setApplying] = useState(false);
  const [confirmed, setConfirmed] = useState(false);
  const [failure, setFailure] = useState<{ report: ApplyReport | null; message: string } | null>(null);
  const applyRef = useRef<HTMLButtonElement>(null);

  const selected = useMemo(() => changes.filter((c) => !excluded.has(c)), [changes, excluded]);

  // What would run, for the selection as it stands.
  useEffect(() => {
    if (selected.length === 0) {
      setPlanned([]);
      setProblem(null);
      return;
    }
    let current = true;
    api
      .previewChanges(conn.id, schema, table, selected)
      .then((p) => {
        if (!current) return;
        setPlanned(p);
        setProblem(null);
      })
      .catch((e) => {
        if (!current) return;
        setPlanned([]);
        setProblem(errorMessage(e));
      });
    return () => {
      current = false;
    };
  }, [conn.id, schema, table, selected]);

  useEffect(() => {
    const onKey = (e: KeyboardEvent) => e.key === "Escape" && !applying && onBack();
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, [onBack, applying]);

  const needsNoTx = planned.some((p) => p.no_transaction);
  const txLocked = driver === "mysql" || needsNoTx;
  const txOn = oneTx && !txLocked;
  const destructiveCount = planned.filter((p) => p.destructive).length;
  const canApply = selected.length > 0 && !problem && !applying && (destructiveCount === 0 || confirmed);

  const apply = async () => {
    setApplying(true);
    setFailure(null);
    try {
      const report = await api.applyChanges(conn.id, schema, table, selected, txOn, confirmed);
      // A change is in the database when every statement it produced ran.
      const ranBy = new Map<number, boolean>();
      planned.forEach((p, i) => ranBy.set(p.change, (ranBy.get(p.change) ?? true) && !!report.statements[i]?.ran));
      const applied = selected.filter((_, k) => ranBy.get(k));
      if (applied.length) onApplied(applied);
      if (!report.committed) {
        setFailure({ report, message: report.statements.find((s) => s.error)?.error ?? "The changes were not applied." });
        setApplying(false);
      }
    } catch (e) {
      setFailure({ report: null, message: errorMessage(e) });
      setApplying(false);
    }
  };

  const failed = failure?.report?.statements.findIndex((s) => s.error) ?? -1;
  const count = selected.length;
  const adds = selected.filter((c) => c.kind === "add_column").length;
  const idxs = selected.filter((c) => c.kind === "add_index").length;
  const risky = selected.filter((c) => badge(c).tone === "red" || badge(c).tone === "amber").length;

  return (
    <div className="overlay" onMouseDown={(e) => e.target === e.currentTarget && !applying && onBack()}>
      <div className="dialog review" role="dialog" aria-modal="true" aria-labelledby={titleId}>
        <div className="dialog-head">
          <h1 id={titleId}>Review changes</h1>
          <button type="button" className="icon-btn" aria-label="Close" disabled={applying} onClick={onBack}>
            <Icon d={PATHS.close} size={16} />
          </button>
        </div>

        <div className="review-body">
          <div className="review-top">
            <span className="dim">
              {driver === "sqlite" ? table : `${schema}.${table}`} on {conn.config.name}
            </span>
            <div className="grow" />
            {adds > 0 && <span className="pill green">{adds} {adds === 1 ? "column" : "columns"}</span>}
            {idxs > 0 && <span className="pill blue">{idxs} {idxs === 1 ? "index" : "indexes"}</span>}
            {risky > 0 && <span className="pill red">{risky} destructive</span>}
          </div>

          {problem && (
            <div className="alert-red" role="alert">
              <Icon d={WARN} size={18} />
              <div>
                <b>These changes cannot be applied</b>
                <span>{problem}</span>
              </div>
            </div>
          )}
          {failure && (
            <div className="alert-red" role="alert">
              <Icon d={WARN} size={18} />
              <div>
                <b>{failed >= 0 ? `Statement ${failed + 1} failed` : "Could not apply the changes"}</b>
                <span>{failure.message}</span>
                {failure.report?.rolled_back && <span>Nothing was changed: the transaction was rolled back.</span>}
                {failure.report?.note && <span>{failure.report.note}</span>}
              </div>
            </div>
          )}

          <ol className="review-list" aria-label="Changes">
            {changes.map((c, i) => {
              const mine = planned.filter((p) => p.change === selected.indexOf(c));
              return (
                <li key={i} className={included(c) ? "" : "off"}>
                  <input
                    type="checkbox"
                    aria-label={`Include change ${i + 1}: ${summarize(c)}`}
                    checked={included(c)}
                    disabled={applying}
                    onChange={(e) =>
                      setExcluded((cur) => {
                        const next = new Set(cur);
                        if (e.target.checked) next.delete(c);
                        else next.add(c);
                        return next;
                      })
                    }
                  />
                  <div className="review-item">
                    <div className="review-item-head">
                      <span className="dim">{i + 1}</span>
                      <span className={"pill " + badge(c).tone}>{badge(c).text}</span>
                    </div>
                    {included(c) && mine.length > 0 ? (
                      <SqlPreview statements={mine.map((m) => m.sql + ";")} />
                    ) : (
                      <span className="dim">{included(c) ? "…" : summarize(c)}</span>
                    )}
                  </div>
                </li>
              );
            })}
          </ol>

          {destructiveCount > 0 && (
            <label className="alert-red confirm-row">
              <input type="checkbox" checked={confirmed} disabled={applying} onChange={(e) => setConfirmed(e.target.checked)} />
              <div>
                <b>Confirm {destructiveCount} destructive {destructiveCount === 1 ? "statement" : "statements"}</b>
                <span>Dropped columns lose their data, and renamed columns break queries that use the old name. {driver === "mysql" ? "MySQL cannot roll these back." : txOn ? "They run in a transaction, so a failure undoes them." : "They are not in a transaction, so they cannot be rolled back."}</span>
              </div>
            </label>
          )}
          <div className="check-row">
            <label className="check" title={driver === "mysql" ? "MySQL commits each statement on its own" : needsNoTx ? "CREATE INDEX CONCURRENTLY cannot run inside a transaction" : undefined}>
              <input type="checkbox" checked={txOn} disabled={txLocked || applying} onChange={(e) => setOneTx(e.target.checked)} />
              Run as one transaction
            </label>
            <label className="check" title="This applies to data edits, which are not built yet">
              <input type="checkbox" disabled />
              Show affected rows first
            </label>
          </div>
          {driver === "mysql" && <p className="dim review-note">MySQL commits every ALTER and CREATE INDEX as it runs. If one fails, the ones before it stay applied.</p>}
        </div>

        <div className="dialog-foot review-foot">
          <span className="dim">
            {count} of {changes.length} {changes.length === 1 ? "change" : "changes"} selected
          </span>
          <div className="grow" />
          <button type="button" className="btn" disabled={applying} onClick={onBack}>
            Back to editing
          </button>
          <button ref={applyRef} type="button" className="btn primary" disabled={!canApply} onClick={() => void apply()}>
            {applying ? "Applying…" : `Apply ${count} ${count === 1 ? "change" : "changes"}`}
          </button>
        </div>
      </div>
    </div>
  );
}
