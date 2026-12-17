import { useEffect, useId, useMemo, useRef, useState } from "react";
import { errorMessage, type ApplyReport, type CurrentRow, type Planned } from "../lib/api";
import { Icon, PATHS } from "./Icon";
import { SqlPreview } from "./SqlPreview";
import type { Conn } from "../lib/types";
import { Button } from "./ui";

export interface Badge {
  text: string;
  tone: "green" | "blue" | "red" | "amber";
}

/** What Review needs to know about the kind of change it lists. */
export interface ReviewSource<T> {
  preview: (items: T[]) => Promise<Planned[]>;
  apply: (items: T[], oneTransaction: boolean, confirmDestructive: boolean) => Promise<ApplyReport>;
  summarize: (item: T) => string;
  badge: (item: T) => Badge;
  /** Present for row edits: lets "Show affected rows first" read the rows as they are now. */
  currentRows?: (items: T[]) => Promise<(CurrentRow | null)[]>;
  /** "change" or "edit", for the footer and the button. */
  noun: string;
}

interface Props<T extends object> {
  conn: Conn;
  /** `public.customers`, shown under the title. */
  subject: string;
  changes: T[];
  source: ReviewSource<T>;
  onBack: () => void;
  /** Called after any attempt, with the items that are now in the database. */
  onApplied: (applied: T[]) => void;
}

const WARN = "M12 3 2 20h20zM12 10v4M12 17h.01";

export function ReviewChangesDialog<T extends object>({ conn, subject, changes, source, onBack, onApplied }: Props<T>) {
  const driver = conn.config.driver;
  const titleId = useId();
  // Left-out changes are tracked by identity, so the list can shrink after a partial apply.
  const [excluded, setExcluded] = useState<Set<T>>(new Set());
  const included = (c: T) => !excluded.has(c);
  const [oneTx, setOneTx] = useState(driver !== "mysql");
  const [planned, setPlanned] = useState<Planned[]>([]);
  const [problem, setProblem] = useState<string | null>(null);
  const [applying, setApplying] = useState(false);
  const [confirmed, setConfirmed] = useState(false);
  const [showRows, setShowRows] = useState(false);
  const [current, setCurrent] = useState<(CurrentRow | null)[] | null>(null);
  const [rowsProblem, setRowsProblem] = useState<string | null>(null);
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
    source
      .preview(selected)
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
  }, [source, selected]);

  // "Show affected rows first": read the rows these edits will touch, as they are now.
  useEffect(() => {
    if (!showRows || !source.currentRows || selected.length === 0) {
      setCurrent(null);
      return;
    }
    let live = true;
    source
      .currentRows(selected)
      .then((r) => live && (setCurrent(r), setRowsProblem(null)))
      .catch((e) => live && (setCurrent(null), setRowsProblem(errorMessage(e))));
    return () => {
      live = false;
    };
  }, [showRows, source, selected]);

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
      const report = await source.apply(selected, txOn, confirmed);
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
  // One pill per kind of change, in the order they appear.
  const pills: { text: string; tone: Badge["tone"]; n: number }[] = [];
  for (const c of selected) {
    const b = source.badge(c);
    const found = pills.find((p) => p.text === b.text);
    if (found) found.n += 1;
    else pills.push({ ...b, n: 1 });
  }
  const noun = source.noun;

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
              {subject} on {conn.config.name}
            </span>
            <div className="grow" />
            {pills.map((p) => (
              <span key={p.text} className={"pill " + p.tone}>
                {p.n} {p.text.toLowerCase()}
              </span>
            ))}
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
                    aria-label={`Include ${noun} ${i + 1}: ${source.summarize(c)}`}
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
                      <span className={"pill " + source.badge(c).tone}>{source.badge(c).text}</span>
                    </div>
                    {included(c) && mine.length > 0 ? (
                      <>
                        <SqlPreview statements={mine.map((m) => m.sql + ";")} />
                        {showRows && current && <CurrentRowLine row={current[selected.indexOf(c)] ?? null} insert={source.badge(c).text === "INSERT"} />}
                      </>
                    ) : (
                      <span className="dim">{included(c) ? "…" : source.summarize(c)}</span>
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
            <label className="check" title={source.currentRows ? undefined : "This applies to row edits"}>
              <input type="checkbox" checked={showRows} disabled={!source.currentRows || applying} onChange={(e) => setShowRows(e.target.checked)} />
              Show affected rows first
            </label>
          </div>
          {rowsProblem && <p className="dim review-note" role="alert">Could not read the affected rows: {rowsProblem}</p>}
          {driver === "mysql" && planned.some((p) => !["UPDATE", "INSERT", "DELETE"].includes(p.label)) && <p className="dim review-note">MySQL commits every ALTER and CREATE INDEX as it runs. If one fails, the ones before it stay applied.</p>}
        </div>

        <div className="dialog-foot review-foot">
          <span className="dim">
            {count} of {changes.length} {changes.length === 1 ? noun : `${noun}s`} selected
          </span>
          <div className="grow" />
          <Button type="button" disabled={applying} onClick={onBack}>
            Back to editing
          </Button>
          <Button ref={applyRef} type="button" variant="primary" disabled={!canApply} onClick={() => void apply()}>
            {applying ? "Applying…" : `Apply ${count} ${count === 1 ? noun : `${noun}s`}`}
          </Button>
        </div>
      </div>
    </div>
  );
}

/** The row an update or delete will touch, as it is in the database now. */
function CurrentRowLine({ row, insert }: { row: CurrentRow | null; insert: boolean }) {
  if (insert) return <span className="dim">Adds a new row.</span>;
  if (!row || !row.row) return <span className="dim review-missing">No row matches now. It may have been changed or deleted.</span>;
  const shown = row.columns.slice(0, 8).map((c, i) => `${c} = ${row.row![i] === null ? "NULL" : String(row.row![i])}`);
  return (
    <span className="dim review-current">
      Now: {shown.join(" · ")}
      {row.columns.length > 8 ? " …" : ""}
    </span>
  );
}
