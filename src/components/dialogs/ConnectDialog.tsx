import { ConfirmDialog } from "@/components/dialogs/ConfirmDialog";
import { Dialog } from "@/components/dialogs/Dialog";
import { hasRefusedStartupWord, unqualifiedTables } from "@/lib/db/sql";
import { useEffect, useRef, useState, useLayoutEffect } from "react";
import {
  api,
  blankConfig,
  errorMessage,
  type ConnectionConfig,
  type Driver,
  type Secrets,
} from "@/lib/api";
import { DRIVER_LABEL } from "@/lib/types";
import { Button } from "@/components/common/ui";
import { DriverIcon } from "@/components/common/driverIcons";
import { AdvancedTab } from "@/components/dialogs/connect/AdvancedTab";
import { PASSWORD_MASK, parseConnectionUrl } from "@/lib/app/connectionUrl";
import { GeneralTab } from "@/components/dialogs/connect/GeneralTab";
import { SshTab } from "@/components/dialogs/connect/SshTab";
import { SslTab } from "@/components/dialogs/connect/SslTab";
import { TestResult, type Test } from "@/components/dialogs/connect/fields";

const DRIVERS: { id: Driver; name: string; sub: string }[] = [
  { id: "mysql", name: "MySQL", sub: "Relational" },
  { id: "postgres", name: "PostgreSQL", sub: "Relational" },
  { id: "sqlite", name: "SQLite", sub: "Embedded file" },
  { id: "mongodb", name: "MongoDB", sub: "Document" },
  { id: "redis", name: "Redis", sub: "Key-value" },
];

type TabId = "general" | "ssh" | "ssl" | "advanced";

interface Props {
  /** The data source being edited, or null for a new one. */
  editing: ConnectionConfig | null;
  /** Whether the edited source is open now, so Save reconnects it. */
  connected: boolean;
  onClose: () => void;
  /**
   * Saves, then connects. Rejects if it could not save. If it saved but could
   * not connect, resolves with the saved id and the reason, and the dialog
   * stays open so the settings can be fixed. Without `connect` it only saves.
   */
  onSave: (config: ConnectionConfig, secrets: Secrets, connect: boolean) => Promise<{ id: string; error: string | null }>;
}

const basename = (path: string) => path.split(/[\\/]/).pop() ?? path;
const stem = (file: string) => file.replace(/\.[^.]+$/, "");
const blankToNull = (s: string | null) => (s && s.trim() ? s.trim() : null);

export function ConnectDialog({ editing, connected, onClose, onSave }: Props) {
  const nameRef = useRef<HTMLInputElement>(null);
  const [cfg, setCfg] = useState<ConnectionConfig>(() => editing ?? blankConfig("mysql"));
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
  // What the running save is doing, or false.
  const [saving, setSaving] = useState<false | "Saving…" | "Connecting…">(false);
  // Which button sent the form, kept while the session setup question is answered.
  const connectAfter = useRef(true);
  const [error, setError] = useState<string | null>(null);

  const server = cfg.driver !== "sqlite";

  useEffect(() => {
    nameRef.current?.focus();
  }, []);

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
    setCfg((c) => {
      const advanced = { ...c.advanced, ...change };
      // A production source is never queried without asking.
      if (advanced.production && advanced.ai_access === "allow") advanced.ai_access = "ask";
      return { ...c, advanced };
    });
    setTest({ state: "idle" });
  };

  const pickDriver = (driver: Driver) => {
    if (editing || driver === cfg.driver) return;
    const fresh = blankConfig(driver);
    setCfg({ ...fresh, name: cfg.name });
    setTab("general");
    setTest({ state: "idle" });
  };

  /**
   * Fill the form from a pasted connection URL. Returns why it could not, or null. The password
   * goes to the password box like a typed one (and on to the Keychain); the URL is not kept.
   */
  const applyUrl = (text: string): string | null => {
    const r = parseConnectionUrl(text);
    if (!r.ok) return r.reason;
    const v = r.value;
    if (editing && v.driver !== cfg.driver) return `This data source is ${DRIVER_LABEL[cfg.driver]}, but the URL is for ${DRIVER_LABEL[v.driver]}. Add a new data source for it.`;
    const base = v.driver === cfg.driver ? cfg : { ...blankConfig(v.driver), name: cfg.name };
    // A URL that only says "TLS on" never picks a weaker check: it turns SSL on and keeps a strict mode
    // already chosen, else checks the certificate fully. "Require" (no check) only comes from the URL
    // saying so (sslmode=require) or from the SSL tab.
    const strict = base.ssl.mode === "verify-ca" || base.ssl.mode === "verify-full";
    const ssl = !v.ssl ? base.ssl : v.sslGeneric ? { ...base.ssl, enabled: true, mode: strict ? base.ssl.mode : ("verify-full" as const) } : { ...base.ssl, enabled: v.ssl !== "disable", mode: v.ssl };
    setCfg({
      ...base,
      host: v.host,
      port: v.port,
      user: v.user,
      database: v.database,
      ssl,
      advanced: v.authSource ? { ...base.advanced, auth_source: v.authSource } : base.advanced,
    });
    // A URL read back from the box carries the mask for a password that was not shown: keep the real one.
    if (v.password !== PASSWORD_MASK) {
      setPassword(v.password);
      setRemovePassword(false);
    }
    setTab("general");
    setTest({ state: "idle" });
    return null;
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

  // What the form holds now, so a test that finishes late is not reported for settings it never tried.
  const form = useRef("");
  useLayoutEffect(() => {
    form.current = JSON.stringify([prepared(), secrets()]);
  });

  const runCheck = async (show: (t: Test) => void, check: () => Promise<string>) => {
    const tried = form.current;
    show({ state: "running" });
    let done: Test;
    try {
      done = { state: "ok", text: await check() };
    } catch (e) {
      done = { state: "fail", text: errorMessage(e) };
    }
    show(form.current === tried ? done : { state: "idle" });
  };

  const runTest = () =>
    runCheck(setTest, async () => {
      const r = await api.testConnection(prepared(), secrets());
      return `Connected · ${DRIVER_LABEL[cfg.driver]} ${r.version} · ${r.millis} ms`;
    });

  const runTunnelTest = () => runCheck(setTunnel, async () => `Tunnel open · ${(await api.testTunnel(prepared(), secrets())).description}`);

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
    setSaving(connectAfter.current ? "Connecting…" : "Saving…");
    setError(null);
    try {
      const r = await onSave(prepared(), secrets(), connectAfter.current);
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


  return (
    <>
    <Dialog
      title={editing ? "Edit data source" : "New data source"}
      onClose={onClose}
      as="form"
      onSubmit={submit}
      formRef={formRef}
    >

        <div className="dialog-body">
          <div className="drivers">
            <span className="section-label">Driver</span>
            {DRIVERS.map((d) => {
              const current = d.id === cfg.driver;
              const locked = !!editing && !current;
              return (
                <button
                  key={d.id}
                  type="button"
                  className={"driver" + (current ? " active" : "")}
                  aria-pressed={current}
                  disabled={locked}
                  title={locked ? "A saved data source keeps its driver" : undefined}
                  onClick={() => pickDriver(d.id)}
                >
                  <DriverIcon driver={d.id} size={18} />
                  <span className="driver-text">
                    <span>{d.name}</span>
                    <span className="driver-sub">{d.sub}</span>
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
              <GeneralTab cfg={cfg} patch={patch} patchAdv={patchAdv} nameRef={nameRef} onNameTyped={() => setNameEdited(true)} changeFile={changeFile} onUrl={applyUrl} secret={{ value: password, setValue: setPassword, stored: stored.password, removed: removePassword, setRemoved: setRemovePassword }} onEdit={() => setTest({ state: "idle" })} unprotected={unprotected} />
            )}

            {tab === "ssh" && (
              <SshTab cfg={cfg} patchSsh={patchSsh} secret={{ value: sshSecret, setValue: setSshSecret, stored: stored.ssh_secret, removed: removeSshSecret, setRemoved: setRemoveSshSecret }} onEdit={() => setTest({ state: "idle" })} tunnel={tunnel} ready={ready} onTest={runTunnelTest} />
            )}

            {tab === "ssl" && <SslTab cfg={cfg} patchSsl={patchSsl} />}

            {tab === "advanced" && <AdvancedTab cfg={cfg} patchAdv={patchAdv} startupRefused={startupRefused} />}

            <div className="test-row">
              <Button type="button" disabled={!ready || test.state === "running"} onClick={runTest}>
                {test.state === "running" ? "Testing…" : "Test connection"}
              </Button>
              <TestResult test={test} />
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
          {editing && (
            <Button
              type="button"
              disabled={!ready || !!saving}
              onClick={() => {
                connectAfter.current = false;
                formRef.current?.requestSubmit();
              }}
            >
              Save
            </Button>
          )}
          {/* Enter in a field presses this one. */}
          <Button type="submit" variant="primary" disabled={!ready || !!saving} onClick={() => (connectAfter.current = true)}>
            {saving ? saving : connected ? "Save & reconnect" : "Save & connect"}
          </Button>
        </div>
    </Dialog>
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
    </>
  );
}
