import type { ConnectionConfig, SslMode } from "@/lib/api";
import { Select } from "@/components/common/ui";
import { FileField } from "@/components/dialogs/connect/fields";

const SSL_MODES: { id: SslMode; label: string }[] = [
  { id: "verify-full", label: "verify-full (check the certificate and host name)" },
  { id: "verify-ca", label: "verify-ca (check the certificate)" },
  { id: "require", label: "require (encrypt, do not verify)" },
  { id: "prefer", label: "prefer (encrypt if the server can)" },
  { id: "disable", label: "disable" },
];

interface Props {
  cfg: ConnectionConfig;
  patchSsl: (change: Partial<ConnectionConfig["ssl"]>) => void;
}

/** SSL: whether to encrypt, how strictly to check the server, and the certificate files. */
export function SslTab({ cfg, patchSsl }: Props) {
  return (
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
          <FileField id="ssl-ca" label="CA certificate" value={cfg.ssl.ca_cert} onChange={(v) => patchSsl({ ca_cert: v })} />
          <FileField id="ssl-cert" label="Client certificate" value={cfg.ssl.client_cert} onChange={(v) => patchSsl({ client_cert: v })} />
          <FileField id="ssl-key" label="Client key" value={cfg.ssl.client_key} onChange={(v) => patchSsl({ client_key: v })} />
        </fieldset>
    </>
  );
}
