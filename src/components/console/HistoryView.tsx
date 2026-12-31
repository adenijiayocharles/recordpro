import { visible } from "@/lib/app/visible";
import { useEffect, useState } from "react";
import { formatCount } from "@/lib/grid/format";
import { useSettings } from "@/lib/app/settings";
import { api, errorMessage, type ConnectionConfig, type HistoryEntry } from "@/lib/api";
import { historyTarget } from "@/lib/app/historyTarget";
import type { Conn } from "@/lib/types";
import { Button, TextInput } from "@/components/common/ui";

interface Props {
  conns: Conn[];
  saved: ConnectionConfig[];
  active: boolean;
  /** Open the statement in a console on the data source it ran on. */
  onOpen: (entry: HistoryEntry, run: boolean) => void;
}

const when = (ms: number) =>
  new Date(ms).toLocaleString("en-GB", { day: "numeric", month: "short", hour: "2-digit", minute: "2-digit", second: "2-digit" });

export function HistoryView({ conns, saved, active, onOpen }: Props) {
  const { historyDays } = useSettings();
  const [setAside, setSetAside] = useState<string | null>(null);
  const [entries, setEntries] = useState<HistoryEntry[]>([]);
  const [search, setSearch] = useState("");
  const [selectedId, setSelectedId] = useState<number | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [confirmClear, setConfirmClear] = useState(false);
  const [reloads, setReloads] = useState(0);
  // Asked again after a clear, which removes the file.
  useEffect(() => {
    api.historySetAside().then(setSetAside, () => undefined);
  }, [reloads]);

  // Reload each time the view is shown, so new runs appear.
  useEffect(() => {
    if (!active) return;
    let current = true;
    const t = setTimeout(
      () =>
        api
          .historyList(search.trim() || null, 500)
          .then((list) => {
            if (!current) return;
            setEntries(list);
            setError(null);
            setSelectedId((id) => (list.some((e) => e.id === id) ? id : (list[0]?.id ?? null)));
          })
          .catch((e) => current && setError(errorMessage(e))),
      search ? 200 : 0,
    );
    return () => {
      current = false;
      clearTimeout(t);
    };
  }, [active, search, reloads]);

  const selected = entries.find((e) => e.id === selectedId) ?? null;
  const found = selected ? historyTarget(selected, conns, saved) : null;
  const target = found?.conn;
  const why = found && !found.conn ? found.why : undefined;
  const clear = async () => {
    try {
      await api.historyClear();
      setConfirmClear(false);
      setReloads((n) => n + 1);
    } catch (e) {
      setError(errorMessage(e));
    }
  };

  return (
    <div className="history">
      <div className="history-list">
        <TextInput
          type="search"
          className="filter"
          aria-label="Search history"
          placeholder="Search statements"
          value={search}
          onChange={(e) => setSearch(e.target.value)}
        />
        <ul role="listbox" aria-label="Past queries">
          {entries.map((e) => (
            <li key={e.id} role="option" aria-selected={e.id === selectedId}>
              <button type="button" className={"history-item" + (e.id === selectedId ? " active" : "")} onClick={() => setSelectedId(e.id)}>
                <span className="history-sql">{e.sql.replace(/\s+/g, " ")}</span>
                <span className="history-meta">
                  <span className={"dot small " + (e.status === "ok" ? "dot-ok" : "dot-bad")} />
                  {e.connection} · {when(e.ts_ms)}
                  {e.client && ` · via ${visible(e.client)}`}
                </span>
              </button>
            </li>
          ))}
        </ul>
        {entries.length === 0 && <p className="results-empty">{search ? `Nothing matches “${search}”.` : "No queries yet. Run one in a console."}</p>}
      </div>

      <div className="history-detail">
        {setAside && (
          <div className="banner error" role="status">
            The history file was damaged, so a new one was started. The old one is kept as {setAside} in the app’s data folder until you clear history or it is older than history is kept.
          </div>
        )}
        {error && (
          <div className="banner error" role="alert">
            {error}
          </div>
        )}
        {selected ? (
          <>
            <div className="stat-cards">
              <div className="stat-card">
                <span className="stat-label">Status</span>
                <span className={"stat-value " + (selected.status === "ok" ? "ok" : "bad")}>{selected.status === "ok" ? "Succeeded" : "Failed"}</span>
              </div>
              <div className="stat-card">
                <span className="stat-label">Rows</span>
                <span className="stat-value">{selected.rows == null ? "—" : formatCount(selected.rows)}</span>
              </div>
              <div className="stat-card">
                <span className="stat-label">Duration</span>
                <span className="stat-value">{formatCount(selected.duration_ms)} ms</span>
              </div>
              <div className="stat-card">
                <span className="stat-label">Data source</span>
                <span className="stat-value">{selected.connection}</span>
              </div>
            </div>
            <span className="section-label">Statement</span>
            <pre className="history-statement">{selected.sql}</pre>
            {selected.message && (
              <>
                <span className="section-label">Output</span>
                <pre className="history-statement bad">{selected.message}</pre>
              </>
            )}
            <div className="history-actions">
              <Button type="button" disabled={!target} title={why} onClick={() => onOpen(selected, false)}>
                Open in editor
              </Button>
              <Button type="button" variant="primary" disabled={!target} title={why} onClick={() => onOpen(selected, true)}>
                Run
              </Button>
            </div>
          </>
        ) : (
          !error && <p className="results-empty">Pick a query to see its details.</p>
        )}
        <div className="grow" />
        <div className="history-foot">
          <span>
            {formatCount(entries.length)} {entries.length === 1 ? "query" : "queries"} · history is kept for {historyDays === 365 ? "1 year" : `${historyDays} days`}
          </span>
          {confirmClear ? (
            <span className="confirm">
              Delete all history?
              <Button type="button" variant="danger" onClick={clear}>
                Delete
              </Button>
              <Button type="button" onClick={() => setConfirmClear(false)}>
                Keep
              </Button>
            </span>
          ) : (
            <Button type="button" disabled={entries.length === 0 && !search && !setAside} onClick={() => setConfirmClear(true)}>
              Clear history
            </Button>
          )}
        </div>
      </div>
    </div>
  );
}
