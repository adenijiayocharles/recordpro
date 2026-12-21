import { useState } from "react";
import type { ConnectionConfig } from "@/lib/api";
import { Button, TextInput } from "@/components/common/ui";
import { SecretField, browseFile, num, type SecretState } from "@/components/dialogs/connect/fields";

function urlPreview(c: ConnectionConfig): string {
  if (c.driver === "sqlite") return `sqlite://${c.file ?? ""}`;
  const scheme = c.driver === "postgres" ? "postgresql" : c.driver;
  return `${scheme}://${c.user ? c.user + "@" : ""}${c.host}:${c.port}${c.database ? "/" + c.database : ""}`;
}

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
  const [url, setUrl] = useState("");
  const [urlProblem, setUrlProblem] = useState<string | null>(null);
  // The URL holds the password, so it is cleared as soon as it has filled the form.
  const fillFromUrl = (text: string) => {
    const problem = onUrl(text);
    setUrlProblem(problem);
    setUrl(problem ? text : "");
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
                  value={url}
                  spellCheck={false}
                  autoComplete="off"
                  placeholder="Paste postgres://user:password@host:5432/db?sslmode=require"
                  aria-invalid={urlProblem ? true : undefined}
                  onChange={(e) => {
                    setUrl(e.target.value);
                    setUrlProblem(null);
                  }}
                  onPaste={(e) => {
                    const text = e.clipboardData.getData("text");
                    if (!/^[a-z][a-z0-9+.-]*:\/\//i.test(text.trim())) return;
                    e.preventDefault();
                    fillFromUrl(text);
                  }}
                  onKeyDown={(e) => {
                    if (e.key === "Enter") {
                      e.preventDefault();
                      fillFromUrl(url);
                    }
                  }}
                />
                <Button type="button" disabled={!url.trim()} onClick={() => fillFromUrl(url)}>
                  Fill in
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

        <div className="url-preview">
          <span className="muted-3">URL</span>
          <span className="url-text">{urlPreview(cfg)}</span>
        </div>
    </>
  );
}
