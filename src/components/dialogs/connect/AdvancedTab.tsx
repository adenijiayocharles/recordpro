import type { ConnectionConfig } from "@/lib/api";
import { TextInput } from "@/components/common/ui";
import { num } from "@/components/dialogs/connect/fields";

interface Props {
  cfg: ConnectionConfig;
  patchAdv: (change: Partial<ConnectionConfig["advanced"]>) => void;
  /** The session setup SQL holds a statement that changes data, which is not allowed. */
  startupRefused: boolean;
}

/** Advanced: timeouts, read-only and production flags, history, reconnecting and the session setup SQL. */
export function AdvancedTab({ cfg, patchAdv, startupRefused }: Props) {
  const server = cfg.driver !== "sqlite";
  const mongo = cfg.driver === "mongodb";
  const redis = cfg.driver === "redis";
  const sql = server && !mongo && !redis;
  return (
    <>
        <div className="field-grid">
          {server && (
            <label className="field grow">
              Connect timeout (seconds)
              <TextInput type="number" className="mono" min={1} value={cfg.advanced.connect_timeout_secs} onChange={(e) => patchAdv({ connect_timeout_secs: Math.max(1, num(e.target.value, 10)) })} />
            </label>
          )}
          <label className="field grow">
            Query timeout (seconds)
            <TextInput type="number" className="mono" min={1} value={cfg.advanced.query_timeout_secs} onChange={(e) => patchAdv({ query_timeout_secs: Math.max(1, num(e.target.value, 300)) })} />
          </label>
          {sql && (
          <label className="field grow">
            Fetch size (rows)
            <TextInput type="number" className="mono" min={1} max={10000} value={cfg.advanced.fetch_size} onChange={(e) => patchAdv({ fetch_size: Math.min(10000, Math.max(1, num(e.target.value, 500))) })} />
          </label>
          )}
        </div>
        {sql && (
          <label className="field">
            Session time zone
            <TextInput
              type="text"
              className="mono"
              value={cfg.advanced.time_zone ?? ""}
              spellCheck={false}
              placeholder="Server default, or a name such as Europe/London"
              onChange={(e) => patchAdv({ time_zone: e.target.value })}
            />
          </label>
        )}
        <label className="check">
          <input type="checkbox" checked={cfg.advanced.read_only} onChange={(e) => patchAdv({ read_only: e.target.checked })} />
          {mongo ? "Read-only: refuse changes to documents and indexes" : redis ? "Read-only: refuse commands that change keys" : "Read-only: refuse statements that change data"}
        </label>
        <label className="check">
          <input type="checkbox" checked={cfg.advanced.production} onChange={(e) => patchAdv({ production: e.target.checked })} />
          Production: ask before anything that changes data{mongo || redis ? "" : " or structure"}
        </label>
        <label className="check">
          <input type="checkbox" checked={cfg.advanced.record_history} onChange={(e) => patchAdv({ record_history: e.target.checked })} />
          Keep a history of what I run here
        </label>
        {server && (
          <>
            <label className="check">
              <input type="checkbox" checked={cfg.advanced.reconnect} onChange={(e) => patchAdv({ reconnect: e.target.checked })} />
              Reconnect automatically when the connection drops
            </label>
            <label className="check">
              <input type="checkbox" checked={cfg.advanced.keep_alive} onChange={(e) => patchAdv({ keep_alive: e.target.checked })} />
              Keep alive: ping the server every 30 seconds
            </label>
            {sql && (
            <label className="field">
              Session setup SQL (runs on every connection, results are not shown)
              <textarea
                className="mono"
                rows={3}
                spellCheck={false}
                value={cfg.advanced.on_connect}
                placeholder="Settings only, for example SET search_path TO app;"
                onChange={(e) => patchAdv({ on_connect: e.target.value })}
              />
              <span className="field-note">
                Runs silently each time a connection opens, for settings such as SET search_path. Rows it returns are discarded, and it is skipped by Test connection. To see a query's results, run it in a console.
              </span>
              {startupRefused && (
                <span className="field-note field-error" role="alert">
                  DELETE, UPDATE, DROP, TRUNCATE, ALTER, RENAME, GRANT and REVOKE are not allowed here, because this runs every time a connection opens.
                </span>
              )}
            </label>
            )}
          </>
        )}
    </>
  );
}
