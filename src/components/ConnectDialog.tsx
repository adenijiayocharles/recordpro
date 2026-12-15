import { useEffect, useId, useRef, useState } from "react";
import { open } from "@tauri-apps/plugin-dialog";
import { Icon, PATHS } from "./Icon";
import { api, errorMessage } from "../lib/api";

const DRIVERS = [
  { id: "postgres", name: "PostgreSQL", sub: "Relational", path: PATHS.table, color: "#7AA2F7" },
  { id: "mysql", name: "MySQL", sub: "Relational", path: PATHS.table, color: "#FF9E64" },
  { id: "sqlite", name: "SQLite", sub: "Embedded file", path: PATHS.sqlite, color: "#9ECE6A" },
  { id: "mssql", name: "SQL Server", sub: "Relational", path: PATHS.table, color: "#F7768E" },
  { id: "clickhouse", name: "ClickHouse", sub: "Columnar", path: PATHS.columnar, color: "#E0AF68" },
  { id: "mongodb", name: "MongoDB", sub: "Document", path: PATHS.document, color: "#BB9AF7" },
  { id: "redis", name: "Redis", sub: "Key-value", path: PATHS.key, color: "#7DCFFF" },
];

const TABS = ["General", "SSH tunnel", "SSL", "Advanced"];

type Test = { state: "idle" } | { state: "running" } | { state: "ok"; text: string } | { state: "fail"; text: string };

interface Props {
  onClose: () => void;
  /** Resolves when connected; rejects with a message to show in the dialog. */
  onConnect: (name: string, path: string) => Promise<void>;
}

const basename = (path: string) => path.split(/[\\/]/).pop() ?? path;
const stem = (file: string) => file.replace(/\.[^.]+$/, "");

export function ConnectDialog({ onClose, onConnect }: Props) {
  const titleId = useId();
  const nameRef = useRef<HTMLInputElement>(null);
  const [name, setName] = useState("");
  const [nameEdited, setNameEdited] = useState(false);
  const [path, setPath] = useState("");
  const [test, setTest] = useState<Test>({ state: "idle" });
  const [saving, setSaving] = useState(false);
  const [error, setError] = useState<string | null>(null);

  useEffect(() => {
    nameRef.current?.focus();
    const onKey = (e: KeyboardEvent) => e.key === "Escape" && onClose();
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, [onClose]);

  const changePath = (value: string) => {
    setPath(value);
    setTest({ state: "idle" });
    if (!nameEdited) setName(value ? stem(basename(value)) : "");
  };

  const browse = async () => {
    const picked = await open({
      multiple: false,
      directory: false,
      filters: [
        { name: "SQLite database", extensions: ["sqlite", "sqlite3", "db", "db3", "s3db", "sl3"] },
        { name: "All files", extensions: ["*"] },
      ],
    });
    if (typeof picked === "string") changePath(picked);
  };

  const runTest = async () => {
    setTest({ state: "running" });
    try {
      const r = await api.testSqlite(path.trim());
      setTest({ state: "ok", text: `Connected · SQLite ${r.version} · ${r.millis} ms` });
    } catch (e) {
      setTest({ state: "fail", text: errorMessage(e) });
    }
  };

  const submit = async (e: React.FormEvent) => {
    e.preventDefault();
    if (!path.trim()) return;
    setSaving(true);
    setError(null);
    try {
      await onConnect(name.trim() || stem(basename(path)), path.trim());
    } catch (err) {
      setError(errorMessage(err));
      setSaving(false);
    }
  };

  const ready = path.trim() !== "";

  return (
    <div className="overlay" onMouseDown={(e) => e.target === e.currentTarget && onClose()}>
      <form className="dialog" role="dialog" aria-modal="true" aria-labelledby={titleId} onSubmit={submit}>
        <div className="dialog-head">
          <h1 id={titleId}>New data source</h1>
          <button type="button" className="icon-btn" aria-label="Close" onClick={onClose}>
            <Icon d={PATHS.close} size={16} />
          </button>
        </div>

        <div className="dialog-body">
          <div className="drivers">
            <span className="section-label">Driver</span>
            {DRIVERS.map((d) => {
              const available = d.id === "sqlite";
              return (
                <button
                  key={d.id}
                  type="button"
                  className={"driver" + (available ? " active" : "")}
                  aria-pressed={available}
                  disabled={!available}
                  title={available ? undefined : "Not available yet"}
                >
                  <Icon d={d.path} size={18} color={d.color} />
                  <span className="driver-text">
                    <span>{d.name}</span>
                    <span className="driver-sub">{available ? d.sub : "Not available yet"}</span>
                  </span>
                </button>
              );
            })}
          </div>

          <div className="dialog-form">
            <div className="tabs" role="tablist">
              {TABS.map((t, i) => (
                <button
                  key={t}
                  type="button"
                  role="tab"
                  aria-selected={i === 0}
                  disabled={i !== 0}
                  title={i === 0 ? undefined : "Not available for SQLite files"}
                  className={"tab" + (i === 0 ? " active" : "")}
                >
                  {t}
                </button>
              ))}
            </div>

            <label className="field">
              Name
              <input
                ref={nameRef}
                type="text"
                value={name}
                placeholder="my-database"
                onChange={(e) => {
                  setName(e.target.value);
                  setNameEdited(true);
                }}
              />
            </label>

            <div className="field">
              <label htmlFor="sqlite-path">File</label>
              <div className="file-row">
                <input
                  id="sqlite-path"
                  type="text"
                  className="mono"
                  value={path}
                  placeholder="/path/to/database.sqlite"
                  spellCheck={false}
                  onChange={(e) => changePath(e.target.value)}
                />
                <button type="button" className="btn" onClick={browse}>
                  Browse…
                </button>
              </div>
            </div>

            <div className="url-preview">
              <span className="muted-3">URL</span>
              <span className="url-text">{path ? `sqlite://${path}` : "sqlite://"}</span>
            </div>

            <div className="test-row">
              <button type="button" className="btn" disabled={!ready || test.state === "running"} onClick={runTest}>
                {test.state === "running" ? "Testing…" : "Test connection"}
              </button>
              <span className={"test-result " + (test.state === "ok" ? "ok" : test.state === "fail" ? "fail" : "")} role="status">
                {test.state === "ok" && <Icon d={PATHS.check} size={14} width={2.5} />}
                {(test.state === "ok" || test.state === "fail") && test.text}
              </span>
            </div>

            {error && (
              <div className="banner error" role="alert">
                {error}
              </div>
            )}
          </div>
        </div>

        <div className="dialog-foot">
          <button type="button" className="btn" onClick={onClose}>
            Cancel
          </button>
          <button type="submit" className="btn primary" disabled={!ready || saving}>
            {saving ? "Connecting…" : "Save & connect"}
          </button>
        </div>
      </form>
    </div>
  );
}
