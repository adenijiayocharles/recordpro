import { ConfirmDialog } from "./ConfirmDialog";
import { hasRefusedStartupWord, unqualifiedTables } from "../lib/sql";
import { useEffect, useId, useRef, useState } from "react";
import { open } from "@tauri-apps/plugin-dialog";
import { Icon, PATHS } from "./Icon";
import {
  api,
  blankConfig,
  errorMessage,
  type ConnectionConfig,
  type Driver,
  type Secrets,
  type SshAuth,
  type SslMode,
} from "../lib/api";
import { DRIVER_LABEL } from "../lib/types";
import { Button, Select, TextInput } from "./ui";

const DRIVERS = [
  { id: "postgres", name: "PostgreSQL", sub: "Relational", path: PATHS.table, color: "var(--k-7aa2f7)" },
  { id: "mysql", name: "MySQL", sub: "Relational", path: PATHS.table, color: "var(--k-ff9e64)" },
  { id: "sqlite", name: "SQLite", sub: "Embedded file", path: PATHS.sqlite, color: "var(--k-9ece6a)" },
  { id: "mssql", name: "SQL Server", sub: "Relational", path: PATHS.table, color: "var(--k-f7768e)" },
  { id: "clickhouse", name: "ClickHouse", sub: "Columnar", path: PATHS.columnar, color: "var(--k-e0af68)" },
  { id: "mongodb", name: "MongoDB", sub: "Document", path: PATHS.document, color: "var(--k-bb9af7)" },
  { id: "redis", name: "Redis", sub: "Key-value", path: PATHS.key, color: "var(--k-7dcfff)" },
];

const SSL_MODES: { id: SslMode; label: string }[] = [
  { id: "verify-full", label: "verify-full (check the certificate and host name)" },
  { id: "verify-ca", label: "verify-ca (check the certificate)" },
  { id: "require", label: "require (encrypt, do not verify)" },
  { id: "prefer", label: "prefer (encrypt if the server can)" },
  { id: "disable", label: "disable" },
];

type TabId = "general" | "ssh" | "ssl" | "advanced";
type Test = { state: "idle" } | { state: "running" } | { state: "ok"; text: string } | { state: "fail"; text: string };

interface Props {
  /** The data source being edited, or null for a new one. */
  editing: ConnectionConfig | null;
  /** Whether the edited source is open now, so Save reconnects it. */
  connected: boolean;
  onClose: () => void;
  /**
   * Saves, then connects. Rejects if it could not save. If it saved but could
   * not connect, resolves with the saved id and the reason, and the dialog
   * stays open so the settings can be fixed.
   */
  onSave: (config: ConnectionConfig, secrets: Secrets) => Promise<{ id: string; error: string | null }>;
}

const basename = (path: string) => path.split(/[\\/]/).pop() ?? path;
const stem = (file: string) => file.replace(/\.[^.]+$/, "");
const blankToNull = (s: string | null) => (s && s.trim() ? s.trim() : null);

function urlPreview(c: ConnectionConfig): string {
  if (c.driver === "sqlite") return `sqlite://${c.file ?? ""}`;
  const scheme = c.driver === "postgres" ? "postgresql" : c.driver;
  return `${scheme}://${c.user ? c.user + "@" : ""}${c.host}:${c.port}${c.database ? "/" + c.database : ""}`;
}

export function ConnectDialog({ editing, connected, onClose, onSave }: Props) {
  const titleId = useId();
  const nameRef = useRef<HTMLInputElement>(null);
  const [cfg, setCfg] = useState<ConnectionConfig>(() => editing ?? blankConfig("postgres"));
  const [tab, setTab] = useState<TabId>("general");
  const [askStartup, setAskStartup] = useState(false);
  // The script the user already agreed to run without a database named.
  const confirmedStartup = useRef<string | null>(null);
  const formRef = useRef<HTMLFormElement>(null);
  const [nameEdited, setNameEdited] = useState(!!editing);
  // Secrets: undefined keeps what the Keychain holds, "" removes it.
  const [password, setPassword] = useState("");
  const [sshSecret, setSshSecret] = useState("");
  const [removePassword, setRemovePassword] = useState(false);
  const [removeSshSecret, setRemoveSshSecret] = useState(false);
  const [stored, setStored] = useState({ password: false, ssh_secret: false });
  const [test, setTest] = useState<Test>({ state: "idle" });
  const [tunnel, setTunnel] = useState<Test>({ state: "idle" });
  const [saving, setSaving] = useState(false);
  const [error, setError] = useState<string | null>(null);

  const server = cfg.driver !== "sqlite";
  const mongo = cfg.driver === "mongodb";
  const redis = cfg.driver === "redis";
  /** SQL-only settings: fetch size, time zone and session SQL. */
  const sql = server && !mongo && !redis;

  useEffect(() => {
    nameRef.current?.focus();
    const onKey = (e: KeyboardEvent) => e.key === "Escape" && onClose();
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, [onClose]);

  useEffect(() => {
    if (editing) api.secretStatus(editing.id).then(setStored).catch(() => undefined);
  }, [editing]);

  const patch = (change: Partial<ConnectionConfig>) => {
    setCfg((c) => ({ ...c, ...change }));
    setTest({ state: "idle" });
  };
  const patchSsh = (change: Partial<ConnectionConfig["ssh"]>) => {
    setCfg((c) => ({ ...c, ssh: { ...c.ssh, ...change } }));
    setTest({ state: "idle" });
    setTunnel({ state: "idle" });
  };
  const patchSsl = (change: Partial<ConnectionConfig["ssl"]>) => {
    setCfg((c) => ({ ...c, ssl: { ...c.ssl, ...change } }));
    setTest({ state: "idle" });
  };
  const patchAdv = (change: Partial<ConnectionConfig["advanced"]>) => {
    setCfg((c) => ({ ...c, advanced: { ...c.advanced, ...change } }));
    setTest({ state: "idle" });
  };

  const pickDriver = (driver: Driver) => {
    if (editing || driver === cfg.driver) return;
    const fresh = blankConfig(driver);
    setCfg({ ...fresh, name: cfg.name });
    setTab("general");
    setTest({ state: "idle" });
  };

  const browse = async (apply: (path: string) => void, filters?: { name: string; extensions: string[] }[]) => {
    const picked = await open({ multiple: false, directory: false, filters });
    if (typeof picked === "string") apply(picked);
  };

  const changeFile = (value: string) => {
    patch({ file: value, ...(nameEdited ? {} : { name: value ? stem(basename(value)) : "" }) });
  };

  /** The config as the server side should see it: blanks become nothing. */
  const prepared = (): ConnectionConfig => ({
    ...cfg,
    name: cfg.name.trim() || (cfg.driver === "sqlite" && cfg.file ? stem(basename(cfg.file)) : cfg.host.trim()),
    file: cfg.driver === "sqlite" ? (cfg.file ?? "").trim() : null,
    host: cfg.host.trim(),
    database: cfg.database.trim(),
    user: cfg.user.trim(),
    ssl: { ...cfg.ssl, ca_cert: blankToNull(cfg.ssl.ca_cert), client_cert: blankToNull(cfg.ssl.client_cert), client_key: blankToNull(cfg.ssl.client_key) },
    ssh: { ...cfg.ssh, host: cfg.ssh.host.trim(), user: cfg.ssh.user.trim(), key_file: blankToNull(cfg.ssh.key_file) },
    advanced: { ...cfg.advanced, time_zone: blankToNull(cfg.advanced.time_zone), auth_source: cfg.advanced.auth_source.trim() },
  });

  const secrets = (): Secrets => ({
    password: removePassword ? "" : password === "" ? undefined : password,
    ssh_secret: removeSshSecret ? "" : sshSecret === "" ? undefined : sshSecret,
  });

  // Mirrors ConnectionConfig::is_unprotected_remote in Rust, which is what enforces it.
  const local = /^(localhost|127\.\d+\.\d+\.\d+|::1|\[::1\])$/i.test(cfg.host.trim());
  const tls = cfg.ssl.enabled && cfg.ssl.mode !== "disable" && cfg.ssl.mode !== "prefer";
  const unprotected = cfg.driver !== "sqlite" && !cfg.ssh.enabled && !tls && !local && cfg.host.trim() !== "";

  const ready = cfg.driver === "sqlite" ? (cfg.file ?? "").trim() !== "" : cfg.host.trim() !== "" && cfg.port > 0;

  const runTest = async () => {
    setTest({ state: "running" });
    try {
      const r = await api.testConnection(prepared(), secrets());
      const label = DRIVER_LABEL[cfg.driver];
      setTest({ state: "ok", text: `Connected · ${label} ${r.version} · ${r.millis} ms` });
    } catch (e) {
      setTest({ state: "fail", text: errorMessage(e) });
    }
  };

  const runTunnelTest = async () => {
    setTunnel({ state: "running" });
    try {
      const r = await api.testTunnel(prepared(), secrets());
      setTunnel({ state: "ok", text: `Tunnel open · ${r.description}` });
    } catch (e) {
      setTunnel({ state: "fail", text: errorMessage(e) });
    }
  };

  const startupRefused = server && hasRefusedStartupWord(cfg.advanced.on_connect);
  const startupTables = server ? [...new Set(unqualifiedTables(cfg.advanced.on_connect))] : [];

  const submit = async (e: React.FormEvent) => {
    e.preventDefault();
    if (!ready || saving) return;
    if (startupRefused) {
      setTab("advanced");
      setError("“Session setup SQL” cannot hold DELETE, UPDATE, DROP, TRUNCATE, ALTER, RENAME, GRANT or REVOKE.");
      return;
    }
    // A query that names no database runs against whatever the connection starts in.
    if (startupTables.length > 0 && confirmedStartup.current !== cfg.advanced.on_connect) {
      setAskStartup(true);
      return;
    }
    setSaving(true);
    setError(null);
    try {
      const r = await onSave(prepared(), secrets());
      if (r.error) {
        // Saved, but the connection failed: the next Save must update this one.
        setCfg((c) => ({ ...c, id: r.id }));
        setPassword("");
        setSshSecret("");
        setRemovePassword(false);
        setRemoveSshSecret(false);
        api.secretStatus(r.id).then(setStored).catch(() => undefined);
        setError(`Saved, but could not connect: ${r.error}`);
        setSaving(false);
      }
    } catch (err) {
      setError(errorMessage(err));
      setSaving(false);
    }
  };

  const tabs: { id: TabId; label: string; off?: string }[] = [
    { id: "general", label: "General" },
    { id: "ssh", label: "SSH tunnel", off: server ? undefined : "SQLite files are opened directly" },
    { id: "ssl", label: "SSL", off: server ? undefined : "SQLite files are not encrypted in transit" },
    { id: "advanced", label: "Advanced" },
  ];

  const result = (t: Test) => (
    <span className={"test-result " + (t.state === "ok" ? "ok" : t.state === "fail" ? "fail" : "")} role="status">
      {t.state === "ok" && <Icon d={PATHS.check} size={14} width={2.5} />}
      {(t.state === "ok" || t.state === "fail") && t.text}
    </span>
  );

  const fileField = (id: string, label: string, value: string | null, apply: (v: string) => void) => (
    <div className="field">
      <label htmlFor={id}>{label}</label>
      <div className="file-row">
        <TextInput id={id} type="text" className="mono" value={value ?? ""} spellCheck={false} onChange={(e) => apply(e.target.value)} />
        <Button type="button" onClick={() => browse(apply)}>
          Browse…
        </Button>
      </div>
    </div>
  );

  const secretField = (
    id: string,
    label: string,
    value: string,
    setValue: (v: string) => void,
    isStored: boolean,
    removed: boolean,
    setRemoved: (v: boolean) => void,
  ) => (
    <div className="field">
      <label htmlFor={id}>{label}</label>
      <TextInput
        id={id}
        type="password"
        autoComplete="off"
        value={value}
        disabled={removed}
        placeholder={isStored && !removed ? "Saved in the macOS Keychain" : ""}
        onChange={(e) => {
          setValue(e.target.value);
          setTest({ state: "idle" });
        }}
      />
      <span className="field-note">
        {isStored ? (
          <label className="check">
            <input
              type="checkbox"
              checked={removed}
              onChange={(e) => {
                setRemoved(e.target.checked);
                setValue("");
              }}
            />
            Remove the saved value
          </label>
        ) : (
          "Stored in the macOS Keychain, never in a file."
        )}
      </span>
    </div>
  );

  const num = (v: string, fallback: number) => (v === "" ? 0 : Number.isFinite(+v) ? Math.max(0, Math.floor(+v)) : fallback);

  return (
    <div className="overlay" onMouseDown={(e) => e.target === e.currentTarget && onClose()}>
      <form ref={formRef} className="dialog" role="dialog" aria-modal="true" aria-labelledby={titleId} onSubmit={submit}>
        <div className="dialog-head">
          <h1 id={titleId}>{editing ? "Edit data source" : "New data source"}</h1>
          <button type="button" className="icon-btn" aria-label="Close" onClick={onClose}>
            <Icon d={PATHS.close} size={16} />
          </button>
        </div>

        <div className="dialog-body">
          <div className="drivers">
            <span className="section-label">Driver</span>
            {DRIVERS.map((d) => {
              const supported = d.id === "sqlite" || d.id === "postgres" || d.id === "mysql" || d.id === "mongodb" || d.id === "redis";
              const current = d.id === cfg.driver;
              const locked = !!editing && !current;
              return (
                <button
                  key={d.id}
                  type="button"
                  className={"driver" + (current ? " active" : "")}
                  aria-pressed={current}
                  disabled={!supported || locked}
                  title={!supported ? "Not available yet" : locked ? "A saved data source keeps its driver" : undefined}
                  onClick={() => supported && pickDriver(d.id as Driver)}
                >
                  <Icon d={d.path} size={18} color={d.color} />
                  <span className="driver-text">
                    <span>{d.name}</span>
                    <span className="driver-sub">{supported ? d.sub : "Not available yet"}</span>
                  </span>
                </button>
              );
            })}
          </div>

          <div className="dialog-form">
            <div className="tabs" role="tablist">
              {tabs.map((t) => (
                <button
                  key={t.id}
                  type="button"
                  role="tab"
                  aria-selected={tab === t.id}
                  disabled={!!t.off}
                  title={t.off}
                  className={"tab" + (tab === t.id ? " active" : "")}
                  onClick={() => setTab(t.id)}
                >
                  {t.label}
                </button>
              ))}
            </div>

            {tab === "general" && (
              <>
                <label className="field">
                  Name
                  <TextInput
                    ref={nameRef}
                    type="text"
                    value={cfg.name}
                    placeholder={server ? "production" : "my-database"}
                    onChange={(e) => {
                      patch({ name: e.target.value });
                      setNameEdited(true);
                    }}
                  />
                </label>

                {cfg.driver === "sqlite" ? (
                  <div className="field">
                    <label htmlFor="sqlite-path">File</label>
                    <div className="file-row">
                      <TextInput
                        id="sqlite-path"
                        type="text"
                        className="mono"
                        value={cfg.file ?? ""}
                        placeholder="/path/to/database.sqlite"
                        spellCheck={false}
                        onChange={(e) => changeFile(e.target.value)}
                      />
                      <Button
                        type="button"
                        onClick={() =>
                          browse(changeFile, [
                            { name: "SQLite database", extensions: ["sqlite", "sqlite3", "db", "db3", "s3db", "sl3"] },
                            { name: "All files", extensions: ["*"] },
                          ])
                        }
                      >
                        Browse…
                      </Button>
                    </div>
                  </div>
                ) : (
                  <>
                    <div className="field-grid">
                      <label className="field grow">
                        Host
                        <TextInput type="text" className="mono" value={cfg.host} spellCheck={false} onChange={(e) => patch({ host: e.target.value })} />
                      </label>
                      <label className="field port">
                        Port
                        <TextInput
                          type="number"
                          className="mono"
                          min={1}
                          max={65535}
                          value={cfg.port || ""}
                          onChange={(e) => patch({ port: Math.min(65535, num(e.target.value, cfg.port)) })}
                        />
                      </label>
                    </div>
                    <div className="field-grid">
                      <label className="field grow">
                        User
                        <TextInput type="text" className="mono" value={cfg.user} spellCheck={false} autoComplete="off" onChange={(e) => patch({ user: e.target.value })} />
                      </label>
                      <div className="grow">
                        {secretField("db-password", "Password", password, setPassword, stored.password, removePassword, setRemovePassword)}
                      </div>
                    </div>
                    <label className="field">
                      {redis ? "Database number" : "Database"}
                      <TextInput
                        type="text"
                        className="mono"
                        value={cfg.database}
                        spellCheck={false}
                        placeholder={cfg.driver === "postgres" ? "defaults to the user name" : mongo ? "blank shows every database" : redis ? "a number, 0 if blank" : "optional"}
                        onChange={(e) => patch({ database: e.target.value })}
                      />
                    </label>
                    {mongo && (
                      <label className="field">
                        Authentication database
                        <TextInput type="text" className="mono" value={cfg.advanced.auth_source} spellCheck={false} placeholder="admin" onChange={(e) => patchAdv({ auth_source: e.target.value })} />
                      </label>
                    )}
                  </>
                )}

                {unprotected && (
                  <div className="banner warn" role="note">
                    <p>
                      This connection is not encrypted.{" "}
                      {cfg.driver === "mysql"
                        ? "MySQL sends the password using a key fetched over the same open connection, so someone on the network path could intercept it."
                        : "Everything sent over it, including your data, could be read by someone on the network path."}{" "}
                      RecordPro will not connect until you turn on SSL (verify-ca or verify-full) or an SSH tunnel, or
                      accept the risk.
                    </p>
                    <label className="check">
                      <input type="checkbox" checked={cfg.advanced.allow_insecure} onChange={(e) => patchAdv({ allow_insecure: e.target.checked })} />I accept this risk
                    </label>
                  </div>
                )}

                <div className="url-preview">
                  <span className="muted-3">URL</span>
                  <span className="url-text">{urlPreview(cfg)}</span>
                </div>
              </>
            )}

            {tab === "ssh" && (
              <>
                <label className="check strong">
                  <input type="checkbox" checked={cfg.ssh.enabled} onChange={(e) => patchSsh({ enabled: e.target.checked })} />
                  Connect through an SSH tunnel
                </label>
                <fieldset className="fieldset" disabled={!cfg.ssh.enabled}>
                  <div className="field-grid">
                    <label className="field grow">
                      Bastion host
                      <TextInput type="text" className="mono" value={cfg.ssh.host} spellCheck={false} placeholder="bastion.example.com" onChange={(e) => patchSsh({ host: e.target.value })} />
                    </label>
                    <label className="field port">
                      Port
                      <TextInput type="number" className="mono" min={1} max={65535} value={cfg.ssh.port || ""} onChange={(e) => patchSsh({ port: Math.min(65535, num(e.target.value, 22)) })} />
                    </label>
                  </div>
                  <label className="field">
                    User
                    <TextInput type="text" className="mono" value={cfg.ssh.user} spellCheck={false} autoComplete="off" onChange={(e) => patchSsh({ user: e.target.value })} />
                  </label>
                  <div className="field">
                    <span id="ssh-auth-l">Authentication</span>
                    <div className="segmented" role="radiogroup" aria-labelledby="ssh-auth-l">
                      {(
                        [
                          ["key", "Key pair"],
                          ["password", "Password"],
                          ["agent", "SSH agent"],
                        ] as [SshAuth, string][]
                      ).map(([id, label]) => (
                        <button key={id} type="button" role="radio" aria-checked={cfg.ssh.auth === id} className={"seg" + (cfg.ssh.auth === id ? " active" : "")} onClick={() => patchSsh({ auth: id })}>
                          {label}
                        </button>
                      ))}
                    </div>
                  </div>
                  {cfg.ssh.auth === "key" && fileField("ssh-key", "Private key file", cfg.ssh.key_file, (v) => patchSsh({ key_file: v }))}
                  {cfg.ssh.auth !== "agent" &&
                    secretField(
                      "ssh-secret",
                      cfg.ssh.auth === "key" ? "Key passphrase" : "SSH password",
                      sshSecret,
                      setSshSecret,
                      stored.ssh_secret,
                      removeSshSecret,
                      setRemoveSshSecret,
                    )}
                  <label className="field narrow">
                    Keep-alive interval (seconds)
                    <TextInput type="number" className="mono" min={0} value={cfg.ssh.keepalive_secs} onChange={(e) => patchSsh({ keepalive_secs: num(e.target.value, 30) })} />
                  </label>
                </fieldset>
                <div className="test-row">
                  <Button type="button" disabled={!cfg.ssh.enabled || !ready || tunnel.state === "running"} onClick={runTunnelTest}>
                    {tunnel.state === "running" ? "Opening…" : "Test tunnel"}
                  </Button>
                  {result(tunnel)}
                </div>
              </>
            )}

            {tab === "ssl" && (
              <>
                <label className="check strong">
                  <input type="checkbox" checked={cfg.ssl.enabled} onChange={(e) => patchSsl({ enabled: e.target.checked })} />
                  Use SSL
                </label>
                <fieldset className="fieldset" disabled={!cfg.ssl.enabled}>
                  <label className="field">
                    Mode
                    <Select value={cfg.ssl.mode} onChange={(e) => patchSsl({ mode: e.target.value as SslMode })}>
                      {SSL_MODES.map((m) => (
                        <option key={m.id} value={m.id}>
                          {m.label}
                        </option>
                      ))}
                    </Select>
                  </label>
                  {fileField("ssl-ca", "CA certificate", cfg.ssl.ca_cert, (v) => patchSsl({ ca_cert: v }))}
                  {fileField("ssl-cert", "Client certificate", cfg.ssl.client_cert, (v) => patchSsl({ client_cert: v }))}
                  {fileField("ssl-key", "Client key", cfg.ssl.client_key, (v) => patchSsl({ client_key: v }))}
                </fieldset>
              </>
            )}

            {tab === "advanced" && (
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
                {!mongo && (
                  <label className="check">
                    <input type="checkbox" checked={cfg.advanced.production} onChange={(e) => patchAdv({ production: e.target.checked })} />
                    Production: ask before any {redis ? "command" : "statement"} that changes data{redis ? "" : " or structure"}
                  </label>
                )}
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
            )}

            <div className="test-row">
              <Button type="button" disabled={!ready || test.state === "running"} onClick={runTest}>
                {test.state === "running" ? "Testing…" : "Test connection"}
              </Button>
              {result(test)}
            </div>

            {error && (
              <div className="banner error" role="alert">
                {error}
              </div>
            )}
          </div>
        </div>

        <div className="dialog-foot">
          <Button type="button" onClick={onClose}>
            Cancel
          </Button>
          <Button type="submit" variant="primary" disabled={!ready || saving}>
            {saving ? "Connecting…" : editing ? (connected ? "Save & reconnect" : "Save & connect") : "Save & connect"}
          </Button>
        </div>
      </form>
      {askStartup && (
        <ConfirmDialog
          title="No database named in the session setup SQL"
          message={`${startupTables.map((t) => `“${t}”`).join(", ")} ${startupTables.length === 1 ? "has" : "have"} no database or schema in front, so ${startupTables.length === 1 ? "it" : "they"} will be looked up in whatever the connection starts in${cfg.database.trim() ? ` (${cfg.database.trim()})` : " (the server's default)"}, every time it opens. Save anyway?`}
          confirmLabel="Save anyway"
          onCancel={() => {
            setAskStartup(false);
            setTab("advanced");
          }}
          onConfirm={() => {
            confirmedStartup.current = cfg.advanced.on_connect;
            setAskStartup(false);
            formRef.current?.requestSubmit();
          }}
        />
      )}
    </div>
  );
}
