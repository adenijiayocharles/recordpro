import { open } from "@tauri-apps/plugin-dialog";
import { Icon, PATHS } from "@/components/common/Icon";
import { Button, TextInput } from "@/components/common/ui";
import { secretStore } from "@/lib/app/platform";

export type Test = { state: "idle" } | { state: "running" } | { state: "ok"; text: string } | { state: "fail"; text: string };

/** A typed number: blank is 0, junk keeps `fallback`, and it never goes below 0. */
export const num = (v: string, fallback: number) => (v === "" ? 0 : Number.isFinite(+v) ? Math.max(0, Math.floor(+v)) : fallback);

/** Ask for a file with the system dialog; `apply` gets the path if one was picked. */
export async function browseFile(apply: (path: string) => void, filters?: { name: string; extensions: string[] }[]) {
  const picked = await open({ multiple: false, directory: false, filters });
  if (typeof picked === "string") apply(picked);
}

/** The result of Test connection or Test tunnel. */
export function TestResult({ test }: { test: Test }) {
  return (
    <span className={"test-result " + (test.state === "ok" ? "ok" : test.state === "fail" ? "fail" : "")} role="status">
      {test.state === "ok" && <Icon d={PATHS.check} size={14} width={2.5} />}
      {(test.state === "ok" || test.state === "fail") && test.text}
    </span>
  );
}

/** A path box with a Browse button. */
export function FileField({ id, label, value, onChange }: { id: string; label: string; value: string | null; onChange: (v: string) => void }) {
  return (
    <div className="field">
      <label htmlFor={id}>{label}</label>
      <div className="file-row">
        <TextInput id={id} type="text" className="mono" value={value ?? ""} spellCheck={false} onChange={(e) => onChange(e.target.value)} />
        <Button type="button" onClick={() => void browseFile(onChange)}>
          Browse…
        </Button>
      </div>
    </div>
  );
}

/** What a password-like box needs: its text, whether one is already in the Keychain, and whether to remove it. */
export interface SecretState {
  value: string;
  setValue: (v: string) => void;
  stored: boolean;
  removed: boolean;
  setRemoved: (v: boolean) => void;
}

/** A password box. The text is never shown back: a saved value only says it is in the Keychain. */
export function SecretField({ id, label, secret, onEdit }: { id: string; label: string; secret: SecretState; onEdit: () => void }) {
  const { value, setValue, stored, removed, setRemoved } = secret;
  return (
    <div className="field">
      <label htmlFor={id}>{label}</label>
      <TextInput
        id={id}
        type="password"
        autoComplete="off"
        value={value}
        disabled={removed}
        placeholder={stored && !removed ? `Saved in the ${secretStore()}` : ""}
        onChange={(e) => {
          setValue(e.target.value);
          onEdit();
        }}
      />
      <span className="field-note">
        {stored ? (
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
          `Stored in the ${secretStore()}, never in a file.`
        )}
      </span>
    </div>
  );
}
