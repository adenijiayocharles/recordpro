import type { ConnectionConfig, SshAuth } from "@/lib/api";
import { Button, TextInput } from "@/components/common/ui";
import { FileField, SecretField, TestResult, num, type SecretState, type Test } from "@/components/dialogs/connect/fields";

interface Props {
  cfg: ConnectionConfig;
  patchSsh: (change: Partial<ConnectionConfig["ssh"]>) => void;
  /** The key passphrase or SSH password. */
  secret: SecretState;
  /** Something about the settings changed, so an earlier test no longer applies. */
  onEdit: () => void;
  tunnel: Test;
  /** The data source itself is filled in enough to try the tunnel. */
  ready: boolean;
  onTest: () => void;
}

/** SSH tunnel: the bastion, how to sign in to it, and a way to test it on its own. */
export function SshTab({ cfg, patchSsh, secret, onEdit, tunnel, ready, onTest }: Props) {
  return (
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
          {cfg.ssh.auth === "key" && <FileField id="ssh-key" label="Private key file" value={cfg.ssh.key_file} onChange={(v) => patchSsh({ key_file: v })} />}
          {cfg.ssh.auth !== "agent" && <SecretField id="ssh-secret" label={cfg.ssh.auth === "key" ? "Key passphrase" : "SSH password"} secret={secret} onEdit={onEdit} />}
          <label className="field narrow">
            Keep-alive interval (seconds)
            <TextInput type="number" className="mono" min={0} value={cfg.ssh.keepalive_secs} onChange={(e) => patchSsh({ keepalive_secs: num(e.target.value, 30) })} />
          </label>
        </fieldset>
        <div className="test-row">
          <Button type="button" disabled={!cfg.ssh.enabled || !ready || tunnel.state === "running"} onClick={onTest}>
            {tunnel.state === "running" ? "Opening…" : "Test tunnel"}
          </Button>
          <TestResult test={tunnel} />
        </div>
    </>
  );
}
