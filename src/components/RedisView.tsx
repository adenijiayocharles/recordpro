import { useCallback, useEffect, useRef, useState } from "react";
import { api, errorMessage, type RedisKey, type RedisKeyDetail, type RedisKind } from "../lib/api";
import { REDIS_KINDS, formatLength, formatTtl, kindColor, kindLabel, prettyText } from "../lib/redis";
import { formatBytes } from "../lib/schemaTools";
import { Icon, PATHS } from "./Icon";
import type { Conn, Status } from "../lib/types";

interface Props {
  conn: Conn;
  db: number;
  /** The key pattern to start from, such as `session:*`. */
  pattern: string;
  active: boolean;
  onStatus: (s: Status) => void;
}

const PAGE = 500;
const NEXT_STEP = "Changing keys comes in the next step";

export function RedisView({ conn, db, pattern: initial, active, onStatus }: Props) {
  const [typed, setTyped] = useState(initial);
  const [applied, setApplied] = useState(initial);
  const [kind, setKind] = useState<RedisKind | null>(null);
  const [keys, setKeys] = useState<RedisKey[]>([]);
  const [cursor, setCursor] = useState("0");
  const [dbSize, setDbSize] = useState(0);
  const [skipped, setSkipped] = useState(0);
  const [loading, setLoading] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [selected, setSelected] = useState<string | null>(null);
  const [detail, setDetail] = useState<RedisKeyDetail | null>(null);
  const [detailError, setDetailError] = useState<string | null>(null);
  const [offset, setOffset] = useState(0);
  const [memory, setMemory] = useState<string | null>(null);
  // Only the newest request may change what is shown.
  const scanSeq = useRef(0);
  const keySeq = useRef(0);

  const scan = useCallback(
    async (reset: boolean, from: string) => {
      const seq = ++scanSeq.current;
      setLoading(true);
      setError(null);
      try {
        const r = await api.redisScan(conn.id, db, applied, kind, reset ? "0" : from);
        if (seq !== scanSeq.current) return;
        setKeys((k) => (reset ? r.keys : [...k, ...r.keys.filter((n) => !k.some((o) => o.name === n.name))]));
        setCursor(r.cursor);
        setDbSize(r.db_size);
        setSkipped(r.skipped);
      } catch (e) {
        if (seq === scanSeq.current) setError(errorMessage(e));
      } finally {
        if (seq === scanSeq.current) setLoading(false);
      }
    },
    [conn.id, db, applied, kind],
  );

  useEffect(() => {
    setKeys([]);
    setCursor("0");
    void scan(true, "0");
  }, [scan]);

  useEffect(() => {
    api.redisMemory(conn.id).then(setMemory).catch(() => setMemory(null));
  }, [conn.id]);

  const open = useCallback(
    async (name: string, at: number) => {
      const seq = ++keySeq.current;
      setSelected(name);
      setDetailError(null);
      try {
        const d = await api.redisKey(conn.id, db, name, at);
        if (seq !== keySeq.current) return;
        setDetail(d);
        setOffset(at);
      } catch (e) {
        if (seq !== keySeq.current) return;
        setDetail(null);
        setDetailError(errorMessage(e));
      }
    },
    [conn.id, db],
  );

  useEffect(() => {
    if (!active) return;
    const more = cursor !== "0";
    onStatus({ rows: `${keys.length.toLocaleString()}${more ? "+" : ""} of ${dbSize.toLocaleString()} keys${memory ? ` · ${memory} used` : ""}` });
  }, [active, keys.length, cursor, dbSize, memory, onStatus]);

  const submit = (e: React.FormEvent) => {
    e.preventDefault();
    const next = typed.trim() || "*";
    if (next === applied) void scan(true, "0");
    else setApplied(next);
  };

  const more = cursor !== "0";
  const pageable = detail && (detail.kind === "list" || detail.kind === "zset");

  return (
    <div className="redis">
      <div className="redis-keys">
        <form className="redis-search" onSubmit={submit}>
          <label className="redis-pattern">
            <Icon d={PATHS.search} size={14} />
            <input type="text" aria-label="Key pattern" value={typed} spellCheck={false} placeholder="*" onChange={(e) => setTyped(e.target.value)} />
          </label>
          <button type="submit" className="btn primary" disabled={loading}>
            Scan
          </button>
        </form>
        <div className="redis-chips" role="group" aria-label="Key type">
          {[null, ...REDIS_KINDS].map((k) => (
            <button key={k ?? "all"} type="button" className={"redis-chip" + (kind === k ? " on" : "")} aria-pressed={kind === k} onClick={() => setKind(k)}>
              {k ?? "All"}
            </button>
          ))}
        </div>
        {error && (
          <div className="banner error" role="alert">
            {error}
          </div>
        )}
        <div className="redis-list" role="listbox" aria-label="Keys">
          {keys.map((k) => (
            <button key={k.name} type="button" role="option" aria-selected={k.name === selected} className={"redis-key" + (k.name === selected ? " on" : "")} onClick={() => void open(k.name, 0)}>
              <span className="redis-badge" style={{ background: kindColor(k.kind) + "24", color: kindColor(k.kind) }}>
                {kindLabel(k.kind)}
              </span>
              <span className="redis-name">{k.name}</span>
              <span className="redis-ttl">{k.ttl_ms >= 0 ? formatTtl(k.ttl_ms) : ""}</span>
            </button>
          ))}
          {!loading && !error && keys.length === 0 && <p className="results-empty">No keys match {applied}{kind ? ` of type ${kind}` : ""}.</p>}
        </div>
        <div className="redis-foot">
          <span>
            {loading ? "Scanning…" : `Showing ${keys.length.toLocaleString()} of ${dbSize.toLocaleString()} keys`}
            {skipped > 0 && ` · ${skipped} not shown (name is not text)`}
          </span>
          {more && !loading && (
            <button type="button" className="link" onClick={() => void scan(false, cursor)}>
              Load more
            </button>
          )}
        </div>
      </div>

      <section className="redis-value" aria-label="Key value">
        {detailError && (
          <div className="banner error" role="alert">
            {detailError}
          </div>
        )}
        {!detail && !detailError && (
          <div className="main-empty">
            <strong>Pick a key</strong>
            <span>Its type, expiry and value show here.</span>
          </div>
        )}
        {detail && (
          <>
            <div className="redis-head">
              <span className="redis-badge big" style={{ background: kindColor(detail.kind) + "24", color: kindColor(detail.kind) }}>
                {detail.kind.toUpperCase()}
              </span>
              <h1>{detail.name}</h1>
              <div className="grow" />
              <button type="button" className="btn primary small" disabled title={NEXT_STEP}>
                Edit value
              </button>
              <button type="button" className="btn small" disabled title={NEXT_STEP}>
                Rename
              </button>
              <button type="button" className="btn small danger" disabled title={NEXT_STEP}>
                Delete
              </button>
            </div>
            <dl className="redis-meta">
              <div>
                <dt>TTL</dt>
                <dd>{formatTtl(detail.ttl_ms)}</dd>
              </div>
              <div>
                <dt>Size</dt>
                <dd>{detail.size === null ? "unknown" : formatBytes(detail.size)}</dd>
              </div>
              <div>
                <dt>Encoding</dt>
                <dd className="mono">{detail.encoding ?? "unknown"}</dd>
              </div>
              <div>
                <dt>Length</dt>
                <dd>{formatLength(detail.kind, detail.length)}</dd>
              </div>
            </dl>
            {detail.value.shape === "text" && (
              <>
                {detail.value.binary && (
                  <div className="banner notice" role="note">
                    This value is not text, so some bytes are shown as �.
                  </div>
                )}
                <pre className="redis-text">{prettyText(detail.value.text)}</pre>
                {detail.value.truncated && <p className="redis-more">Only the first 1 MB is shown.</p>}
              </>
            )}
            {detail.value.shape === "table" && (
              <>
                <div className="redis-table-wrap">
                  <table className="redis-table">
                    <thead>
                      <tr>
                        <th scope="col">{detail.value.columns[0]}</th>
                        <th scope="col">{detail.value.columns[1]}</th>
                      </tr>
                    </thead>
                    <tbody>
                      {detail.value.rows.map((r, i) => (
                        <tr key={i}>
                          <th scope="row">{r[0]}</th>
                          <td>{r[1]}</td>
                        </tr>
                      ))}
                    </tbody>
                  </table>
                </div>
                {(detail.value.truncated || offset > 0) && (
                  <div className="redis-pager">
                    <span>
                      {pageable ? `Items ${(offset + 1).toLocaleString()}–${(offset + detail.value.rows.length).toLocaleString()} of ${detail.length.toLocaleString()}` : `First ${detail.value.rows.length.toLocaleString()} of ${detail.length.toLocaleString()} shown`}
                    </span>
                    {pageable && (
                      <>
                        <button type="button" className="btn small" disabled={offset === 0} onClick={() => void open(detail.name, Math.max(0, offset - PAGE))}>
                          Previous
                        </button>
                        <button type="button" className="btn small" disabled={!detail.value.truncated} onClick={() => void open(detail.name, offset + PAGE)}>
                          Next
                        </button>
                      </>
                    )}
                  </div>
                )}
              </>
            )}
            {detail.value.shape === "note" && <p className="redis-more">{detail.value.note}</p>}
          </>
        )}
        <div className="redis-console" aria-label="Console">
          <span className="redis-console-title">Console</span>
          <span className="redis-prompt">
            {conn.config.host}:{conn.config.port}&gt; <span className="muted">The redis-cli console comes in the next step</span>
          </span>
        </div>
      </section>
    </div>
  );
}
