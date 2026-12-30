import { SOURCE_COLORS } from "@/lib/app/sourceColor";
import { useState } from "react";
import type { ConnectionConfig } from "@/lib/api";
import { Button, TextInput } from "@/components/common/ui";
import { PASSWORD_MASK, buildConnectionUrl } from "@/lib/app/connectionUrl";
import { copyText } from "@/lib/app/clipboard";
import { useFlash } from "@/lib/hooks/useFlash";
import { SecretField, browseFile, num, type SecretState } from "@/components/dialogs/connect/fields";
import { secretStore } from "@/lib/app/platform";

/** What a URL for each database looks like, shown in the empty box. */
const URL_EXAMPLE: Partial<Record<ConnectionConfig["driver"], string>> = {
  postgres: "Paste postgresql://user:password@host:5432/database?sslmode=require",
  mysql: "Paste mysql://user:password@host:3306/database?ssl-mode=REQUIRED",
  mongodb: "Paste mongodb://user:password@host:27017/database?authSource=admin",
  redis: "Paste redis://:password@host:6379/0 (rediss:// for TLS)",
};

interface Props {
  cfg: ConnectionConfig;
  patch: (change: Partial<ConnectionConfig>) => void;
  patchAdv: (change: Partial<ConnectionConfig["advanced"]>) => void;
  nameRef: React.Ref<HTMLInputElement>;
  /** The name was typed by hand, so choosing a file no longer renames the source. */
  onNameTyped: () => void;
  changeFile: (path: string) => void;
  /** Fill the form from a connection URL; returns why it could not, or null. */
  onUrl: (text: string) => string | null;
  /** The database password. */
  secret: SecretState;
  onEdit: () => void;
  /** A remote server with neither SSL nor a tunnel. */
  unprotected: boolean;
}

/** General: the name, where the database is, and who connects to it. */
export function GeneralTab({ cfg, patch, patchAdv, nameRef, onNameTyped, changeFile, onUrl, secret, onEdit, unprotected }: Props) {
  // `draft` is text being typed into the URL box; otherwise the box shows the form's own URL.
  const [draft, setDraft] = useState<string | null>(null);
  const [urlProblem, setUrlProblem] = useState<string | null>(null);
  const [reveal, setReveal] = useState(false);
  const [copied, flashCopied] = useFlash<boolean>();
  const typed = secret.value !== "";
  const shownPassword = typed ? (reveal ? secret.value : PASSWORD_MASK) : secret.stored && !secret.removed ? PASSWORD_MASK : "";
  const formUrl = buildConnectionUrl(cfg, shownPassword) ?? "";
  const applyDraft = (text: string) => {
    const problem = onUrl(text);
    setUrlProblem(problem);
    setDraft(problem ? text : null);
  };
  const server = cfg.driver !== "sqlite";
  const mongo = cfg.driver === "mongodb";
  const redis = cfg.driver === "redis";
  return (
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
              onNameTyped();
            }}
          />
        </label>

        <div className="field">
          Colour
          <div className="swatches" role="radiogroup" aria-label="Colour">
            {[{ id: "", label: "No colour", value: undefined }, ...SOURCE_COLORS].map((c) => (
              <label key={c.id} className="swatch" title={c.label} style={{ background: c.value }}>
                <input type="radio" name="source-color" aria-label={c.label} checked={cfg.advanced.color === c.id} onChange={() => patchAdv({ color: c.id })} />
              </label>
            ))}
          </div>
        </div>
        <label className="check">
          <input type="checkbox" checked={cfg.advanced.production} onChange={(e) => patchAdv({ production: e.target.checked })} />
          Production: ask before anything that changes data{mongo || redis ? "" : " or structure"}
        </label>

        {!mongo && !redis && (
          <div className="field">
            <label htmlFor="ai-access">AI access</label>
            <select id="ai-access" value={cfg.advanced.ai_access} onChange={(e) => patchAdv({ ai_access: e.target.value as ConnectionConfig["advanced"]["ai_access"] })}>
              <option value="off">Off</option>
              <option value="ask">Ask</option>
              <option value="allow" disabled={cfg.advanced.production}>
                Allow
              </option>
            </select>
            <span className="field-note">Lets AI assistants read this source. Rows they read go to their provider.</span>
          </div>
        )}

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
                  browseFile(changeFile, [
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
            <div className="field">
              <label htmlFor="conn-url">Connection URL</label>
              <div className="file-row">
                <TextInput
                  id="conn-url"
                  type="text"
                  className="mono"
                  value={draft ?? formUrl}
                  spellCheck={false}
                  autoComplete="off"
                  placeholder={URL_EXAMPLE[cfg.driver] ?? ""}
                  aria-invalid={urlProblem ? true : undefined}
                  onChange={(e) => {
                    setDraft(e.target.value);
                    setUrlProblem(null);
                  }}
                  onPaste={(e) => {
                    const text = e.clipboardData.getData("text");
                    if (!/^[a-z][a-z0-9+.-]*:\/\//i.test(text.trim())) return;
                    e.preventDefault();
                    applyDraft(text);
                  }}
                  onKeyDown={(e) => {
                    if (e.key === "Enter") {
                      e.preventDefault();
                      if (draft !== null) applyDraft(draft);
                    }
                  }}
                  onBlur={() => {
                    if (draft !== null && draft.trim() && draft !== formUrl) applyDraft(draft);
                    else if (draft !== null && !urlProblem) setDraft(null);
                  }}
                />
                <Button type="button" disabled={!typed} title={typed ? undefined : `The password is hidden: it is saved in the ${secretStore()}, or not set`} onClick={() => setReveal((r) => !r)}>
                  {reveal ? "Hide password" : "Show password"}
                </Button>
                <Button type="button" onClick={() => void copyText(draft ?? formUrl).then((ok) => flashCopied(ok))}>
                  {copied ? "Copied" : "Copy"}
                </Button>
              </div>
              {urlProblem && (
                <span className="field-note field-error" role="alert">
                  {urlProblem}
                </span>
              )}
            </div>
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
                <SecretField id="db-password" label="Password" secret={secret} onEdit={onEdit} />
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
    </>
  );
}
