import { useEffect, useState, type ReactNode } from "react";
import { ACCENTS, DEFAULTS, getSettings, saveSettings, type Settings } from "../lib/settings";
import { Button, Select, TextInput } from "./ui";

type Section = "appearance" | "editor" | "results" | "queries";
const SECTIONS: { id: Section; label: string }[] = [
  { id: "appearance", label: "Appearance" },
  { id: "editor", label: "Editor" },
  { id: "results", label: "Results" },
  { id: "queries", label: "Queries and history" },
];

function Row({ label, note, children }: { label: string; note?: string; children: ReactNode }) {
  return (
    <div className="set-row">
      <div className="set-label">
        {label}
        {note && <span className="set-note">{note}</span>}
      </div>
      <div className="set-control">{children}</div>
    </div>
  );
}

function Check({ label, checked, onChange }: { label: string; checked: boolean; onChange: (v: boolean) => void }) {
  return (
    <label className="set-check">
      <input type="checkbox" checked={checked} onChange={(e) => onChange(e.target.checked)} />
      {label}
    </label>
  );
}

/** Settings are a draft until Apply or OK, so Cancel throws every change away. */
export function SettingsDialog({ onClose }: { onClose: () => void }) {
  const [draft, setDraft] = useState<Settings>(getSettings);
  const [section, setSection] = useState<Section>("appearance");
  const set = <K extends keyof Settings>(k: K, v: Settings[K]) => setDraft((d) => ({ ...d, [k]: v }));
  const number = (k: "editorSize" | "editorLine" | "indentSize") => (e: React.ChangeEvent<HTMLInputElement>) => {
    const n = Number(e.target.value);
    if (e.target.value !== "" && Number.isFinite(n)) set(k, n);
  };

  useEffect(() => {
    const onKey = (e: KeyboardEvent) => e.key === "Escape" && onClose();
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, [onClose]);

  return (
    <div className="overlay" onMouseDown={(e) => e.target === e.currentTarget && onClose()}>
      <div className="dialog settings-dialog" role="dialog" aria-modal="true" aria-label="Settings">
        <div className="dialog-head">
          <h1>Settings</h1>
        </div>
        <div className="dialog-body">
          <nav className="set-nav" aria-label="Sections">
            {SECTIONS.map((s) => (
              <button key={s.id} type="button" className={"set-nav-item" + (section === s.id ? " active" : "")} aria-current={section === s.id ? "page" : undefined} onClick={() => setSection(s.id)}>
                {s.label}
              </button>
            ))}
          </nav>
          <div className="set-pane">
            {section === "appearance" && (
              <>
                <h2>Appearance</h2>
                <Row label="Theme">
                  <Select value={draft.theme} onChange={(e) => set("theme", e.target.value as Settings["theme"])}>
                    <option value="dark">Dark</option>
                    <option value="light">Light</option>
                    <option value="system">Match system</option>
                  </Select>
                </Row>
                <Row label="Accent colour">
                  <div className="swatches" role="radiogroup" aria-label="Accent colour">
                    {ACCENTS.map((c) => (
                      <button key={c} type="button" role="radio" aria-checked={draft.accent === c} aria-label={c} className={"swatch" + (draft.accent === c ? " on" : "")} style={{ background: c }} onClick={() => set("accent", c)} />
                    ))}
                  </div>
                </Row>
                <Row label="Editor font">
                  <Select value={draft.editorFont} onChange={(e) => set("editorFont", e.target.value as Settings["editorFont"])}>
                    <option>JetBrains Mono</option>
                    <option>SF Mono</option>
                    <option>Menlo</option>
                  </Select>
                </Row>
                <Row label="Size (px)">
                  <TextInput type="number" min={10} max={24} value={draft.editorSize} onChange={number("editorSize")} />
                </Row>
                <Row label="Line height (px)">
                  <TextInput type="number" min={14} max={40} value={draft.editorLine} onChange={number("editorLine")} />
                </Row>
              </>
            )}
            {section === "editor" && (
              <>
                <h2>Editor</h2>
                <Row label="Indent with">
                  <Select value={draft.indentWith} onChange={(e) => set("indentWith", e.target.value as Settings["indentWith"])}>
                    <option value="spaces">Spaces</option>
                    <option value="tabs">Tabs</option>
                  </Select>
                </Row>
                <Row label="Indent size">
                  <TextInput type="number" min={1} max={8} value={draft.indentSize} onChange={number("indentSize")} />
                </Row>
                <Row label="Display">
                  <div className="set-checks">
                    <Check label="Show line numbers" checked={draft.lineNumbers} onChange={(v) => set("lineNumbers", v)} />
                    <Check label="Highlight current line" checked={draft.highlightLine} onChange={(v) => set("highlightLine", v)} />
                    <Check label="Wrap long lines" checked={draft.wrapLines} onChange={(v) => set("wrapLines", v)} />
                  </div>
                </Row>
                <Row label="Typing assistance">
                  <div className="set-checks">
                    <Check label="Auto-close brackets and quotes" checked={draft.closeBrackets} onChange={(v) => set("closeBrackets", v)} />
                    <Check label="Suggest completions while typing" checked={draft.suggest} onChange={(v) => set("suggest", v)} />
                  </div>
                </Row>
              </>
            )}
            {section === "results" && (
              <>
                <h2>Results</h2>
                <Row label="Show NULL as">
                  <Select value={draft.nullText} onChange={(e) => set("nullText", e.target.value as Settings["nullText"])}>
                    <option value="<null>">&lt;null&gt;</option>
                    <option value="NULL">NULL</option>
                    <option value="">Empty cell</option>
                  </Select>
                </Row>
              </>
            )}
            {section === "queries" && (
              <>
                <h2>Queries and history</h2>
                <Row label="New data sources" note="Each source can still change this under Advanced.">
                  <Check label="Start in read-only mode" checked={draft.newReadOnly} onChange={(v) => set("newReadOnly", v)} />
                </Row>
                <Row label="Keep history for" note="Older entries are deleted when you press Apply or OK, and each time the app starts.">
                  <Select value={draft.historyDays} onChange={(e) => set("historyDays", Number(e.target.value) as Settings["historyDays"])}>
                    <option value={7}>7 days</option>
                    <option value={30}>30 days</option>
                    <option value={90}>90 days</option>
                    <option value={365}>1 year</option>
                  </Select>
                </Row>
              </>
            )}
          </div>
        </div>
        <div className="dialog-foot">
          <Button onClick={() => setDraft(DEFAULTS)} style={{ marginRight: "auto" }}>
            Reset to defaults
          </Button>
          <Button onClick={onClose}>Cancel</Button>
          <Button onClick={() => saveSettings(draft)}>Apply</Button>
          <Button
            variant="primary"
            onClick={() => {
              saveSettings(draft);
              onClose();
            }}
          >
            OK
          </Button>
        </div>
      </div>
    </div>
  );
}
