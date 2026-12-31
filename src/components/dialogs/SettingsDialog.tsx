import { useEffect, useState, type ReactNode } from "react";
import { AiSettings } from "@/components/dialogs/AiSettings";
import { Dialog } from "@/components/dialogs/Dialog";
import { ACTIONS, FIXED, bindingFor, bindingFromEvent, conflict, show, type ActionId } from "@/lib/app/keymap";
import { ACCENTS, DEFAULTS, ZOOMS, getSettings, saveSettings, useSettings, type Settings } from "@/lib/app/settings";
import { appFonts, editorFonts } from "@/lib/app/fonts";
import { Button, Select, TextInput } from "@/components/common/ui";
import { appVersion, updater, useUpdate } from "@/lib/app/updater";
import { isWindows } from "@/lib/app/platform";
import { useFlash } from "@/lib/hooks/useFlash";

type Section = "appearance" | "editor" | "data" | "keymap" | "queries" | "ai" | "updates" | "drivers";
const SECTIONS: { id: Section; label: string }[] = [
  { id: "appearance", label: "Appearance" },
  { id: "editor", label: "Editor" },
  { id: "data", label: "Data views" },
  { id: "keymap", label: "Keymap" },
  { id: "queries", label: "Queries and history" },
  { id: "ai", label: "AI access" },
  { id: "updates", label: "Updates" },
  { id: "drivers", label: "Drivers" },
];

function Row({ label, note, children }: { label: string; note?: string; children: ReactNode }) {
  return (
    <div className="set-row">
      <div className="set-label">
        <span>
          {label}
          {note && <span className="set-note">{note}</span>}
        </span>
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

type Choice = readonly [string, string];

/** Settings are a draft until Apply or OK, so Cancel throws every change away. */

export function SettingsDialog({ onClose, onInstall, section: first }: { onClose: () => void; onInstall: () => void; section?: Section }) {
  const [draft, setDraft] = useState<Settings>(getSettings);
  const [section, setSection] = useState<Section>(first ?? "appearance");
  // The File menu can ask for a section while this is already open.
  useEffect(() => {
    if (first) setSection(first);
  }, [first]);
  const update = useUpdate();
  const [version, setVersion] = useState("");
  useEffect(() => {
    appVersion().then(setVersion, () => setVersion(""));
  }, []);
  const [recording, setRecording] = useState<ActionId | null>(null);
  const [keyError, setKeyError] = useState<string | null>(null);
  // What the last button did, shown only while the form is still as that button left it.
  const [done, flashDone] = useFlash<{ text: string; draft: Settings }>(3000);
  // The View menu zooms while this is open, and Apply must not put the old size back.
  const { zoom } = useSettings();
  useEffect(() => setDraft((d) => ({ ...d, zoom })), [zoom]);
  const set = <K extends keyof Settings>(k: K, v: Settings[K]) => setDraft((d) => ({ ...d, [k]: v }));

  const number = (k: { [K in keyof Settings]: Settings[K] extends number ? K : never }[keyof Settings]) => (e: React.ChangeEvent<HTMLInputElement>) => {
    const n = Number(e.target.value);
    if (e.target.value !== "" && Number.isFinite(n)) set(k, n as never);
  };
  const num = (k: Parameters<typeof number>[0], min: number, max: number, width?: number) => (
    <TextInput type="number" min={min} max={max} value={draft[k] as number} style={width ? { width } : undefined} onChange={number(k)} />
  );
  const pick = <K extends keyof Settings>(k: K, options: readonly Choice[]) => (
    <Select value={String(draft[k])} onChange={(e) => set(k, (typeof draft[k] === "number" ? Number(e.target.value) : e.target.value) as Settings[K])}>
      {options.map(([v, label]) => (
        <option key={v} value={v}>
          {label}
        </option>
      ))}
    </Select>
  );
  const check = (k: { [K in keyof Settings]: Settings[K] extends boolean ? K : never }[keyof Settings], label: string) => (
    <Check label={label} checked={draft[k] as boolean} onChange={(v) => set(k, v as never)} />
  );

  // While a shortcut is being recorded, the next key press is taken as the new shortcut.
  useEffect(() => {
    if (!recording) return;
    const onKey = (e: KeyboardEvent) => {
      e.preventDefault();
      e.stopPropagation();
      if (e.key === "Escape") {
        setRecording(null);
        setKeyError(null);
        return;
      }
      const b = bindingFromEvent(e);
      if (!b) return;
      const clash = conflict(recording, b, draft.keys);
      if (clash) {
        setKeyError(`${show(b)} is already used by “${clash}”.`);
        return;
      }
      setDraft((d) => ({ ...d, keys: { ...d.keys, [recording]: b } }));
      setRecording(null);
      setKeyError(null);
    };
    window.addEventListener("keydown", onKey, true);
    return () => window.removeEventListener("keydown", onKey, true);
  }, [recording, draft.keys]);


  const drivers = [
    ["SQLite", "Files and the built-in sample"],
    ["PostgreSQL", "Relational"],
    ["MySQL", "Relational (MariaDB too)"],
    ["MongoDB", "Documents"],
    ["Redis", "Keys and values"],
  ] as const;

  return (
    <Dialog
      label="Settings"
      title="Settings"
      onClose={onClose}
      closeButton={false}
      // While a shortcut is being recorded, Escape belongs to the recorder.
      escape={!recording}
      className="settings-dialog"
    >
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
                <Row label="Theme">{pick("theme", [["dark", "Dark"], ["black", "True dark"], ["light", "Light"], ["system", "Match system"]])}</Row>
                <Row label="Interface size" note="Everything in the window. Also in the View menu.">
                  {pick("zoom", ZOOMS.map((z) => [String(z), `${z}%`] as const))}
                </Row>
                <Row label="Accent colour">
                  <div className="swatches" role="radiogroup" aria-label="Accent colour">
                    {ACCENTS.map((c) => (
                      <button key={c} type="button" role="radio" aria-checked={draft.accent === c} aria-label={c} className={"swatch" + (draft.accent === c ? " on" : "")} style={{ background: c }} onClick={() => set("accent", c)} />
                    ))}
                  </div>
                </Row>
                <Row label="Density" note="The height of rows in the Database Explorer.">
                  {pick("density", [["compact", "Compact"], ["comfortable", "Comfortable"], ["roomy", "Roomy"]])}
                </Row>
                <Row label="Open tables with" note="In the Database Explorer. Enter always opens.">
                  {pick("openTableOn", [["single", "Single click"], ["double", "Double click"]])}
                </Row>
                <Row label="App font">{pick("appFont", appFonts())}</Row>
                <Row label="Editor font">{pick("editorFont", editorFonts())}</Row>
                <Row label="Size (px)">{num("editorSize", 10, 24, 90)}</Row>
                <Row label="Line height (px)">{num("editorLine", 14, 40, 90)}</Row>
              </>
            )}
            {section === "editor" && (
              <>
                <h2>Editor</h2>
                <Row label="Indent with">{pick("indentWith", [["spaces", "Spaces"], ["tabs", "Tabs"]])}</Row>
                <Row label="Indent size">{num("indentSize", 1, 8, 90)}</Row>
                <Row label="Keyword case" note="How suggested keywords are written.">
                  {pick("keywordCase", [["upper", "UPPERCASE"], ["lower", "lowercase"]])}
                </Row>
                <Row label="New lines">{check("autoIndent", "Keep the indentation of the line above")}</Row>
                <Row label="Display">
                  <div className="set-checks">
                    {check("lineNumbers", "Show line numbers")}
                    {check("highlightLine", "Highlight current line")}
                    {check("wrapLines", "Wrap long lines")}
                    {check("showWhitespace", "Show whitespace characters")}
                  </div>
                </Row>
                <Row label="Ruler column" note="0 hides the guide line.">{num("ruler", 0, 200, 90)}</Row>
                <Row label="Cursor style">{pick("cursor", [["line", "Line"], ["block", "Block"], ["underline", "Underline"]])}</Row>
                <Row label="Typing assistance">
                  <div className="set-checks">
                    {check("closeBrackets", "Auto-close brackets and quotes")}
                    {check("suggest", "Suggest completions while typing")}
                  </div>
                </Row>
                <Row label="Completion delay (ms)">{num("completionDelay", 0, 2000, 90)}</Row>
                <Row label="Accept a suggestion with">{pick("acceptWith", [["both", "Tab or Enter"], ["tab", "Tab"], ["enter", "Enter"]])}</Row>
              </>
            )}
            {section === "data" && (
              <>
                <h2>Data views</h2>
                <Row label="Show NULL as">{pick("nullText", [["<null>", "<null>"], ["NULL", "NULL"], ["", "Empty cell"]])}</Row>
                <Row label="Number format">{pick("numberFormat", [["en", "1,234.50"], ["de", "1.234,50"], ["fr", "1 234,50"], ["raw", "Raw"]])}</Row>
                <Row label="Decimal places" note="For decimal columns.">
                  {pick("decimals", [["-1", "As the database sends"], ...[0, 1, 2, 3, 4, 5, 6].map((n) => [String(n), String(n)] as const)])}
                </Row>
                <Row label="Date">{pick("dateFormat", [["iso", "2026-12-13"], ["dmy", "13/12/2026"], ["mdy", "12/13/2026"]])}</Row>
                <Row label="Time">{pick("timeFormat", [["24", "24-hour"], ["12", "12-hour"]])}</Row>
                <Row label="Time zone" note="Only for values that carry their own offset, such as timestamptz. A time with no offset has no known zone and is shown as sent.">
                  {pick("timeZone", [["database", "As the database sent it"], ["local", "This computer's zone"], ["utc", "UTC"]])}
                </Row>
                <Row label="Binary" note="Hex and Base64 need the bytes, which only PostgreSQL sends. MySQL and SQLite show their size.">
                  {pick("binaryAs", [["hex", "Hex"], ["base64", "Base64"], ["size", "Size only"]])}
                </Row>
                <Row label="True and false">{pick("boolAs", [["text", "true / false"], ["mark", "✓ / ✗"], ["bit", "1 / 0"]])}</Row>
                <Row label="Max column width (px)" note="For the starting width; you can still drag wider.">{num("maxColumnWidth", 120, 1200, 100)}</Row>
                <Row label="Long text cut-off (characters)" note="The full value is in the tooltip.">{num("cutoff", 20, 5000, 100)}</Row>
                <Row label="Row height">{pick("rowHeight", [["compact", "Compact"], ["normal", "Normal"], ["tall", "Tall"]])}</Row>
                <Row label="Grid">
                  <div className="set-checks">
                    {check("rowNumbers", "Show row numbers")}
                    {check("zebra", "Zebra stripes")}
                    {check("typeIcons", "Show column type icons")}
                    {check("pinKeys", "Keep primary key columns in view")}
                    {check("highlightEdited", "Highlight edited cells")}
                  </div>
                </Row>
                <Row label="Editing">
                  <div className="set-checks">
                    {check("doubleClickEdit", "Open a cell with a double-click (otherwise a single click)")}
                    {check("confirmDelete", "Ask before marking a row for deletion")}
                  </div>
                </Row>
                <p className="set-foot">These change how values are shown. Exports, edits and the cell tooltip keep the value as the database holds it. Edits are always collected in Review changes before anything is written.</p>
              </>
            )}
            {section === "keymap" && (
              <>
                <h2>Keymap</h2>
                <table className="set-table">
                  <thead>
                    <tr>
                      <th>Action</th>
                      <th>Where</th>
                      <th>Shortcut</th>
                      <th />
                    </tr>
                  </thead>
                  <tbody>
                    {ACTIONS.map((a) => (
                      <tr key={a.id}>
                        <td>{a.label}</td>
                        <td className="dim">{a.scope}</td>
                        <td>
                          <kbd className={"set-kbd" + (recording === a.id ? " recording" : "")}>{recording === a.id ? "Press keys…" : show(bindingFor(a.id, draft.keys))}</kbd>
                        </td>
                        <td className="set-actions">
                          <button type="button" className="link" onClick={() => (setKeyError(null), setRecording(recording === a.id ? null : a.id))}>
                            {recording === a.id ? "Cancel" : "Change"}
                          </button>
                          {draft.keys[a.id] && (
                            <button type="button" className="link" onClick={() => setDraft((d) => ({ ...d, keys: Object.fromEntries(Object.entries(d.keys).filter(([k]) => k !== a.id)) }))}>
                              Reset
                            </button>
                          )}
                        </td>
                      </tr>
                    ))}
                  </tbody>
                </table>
                {keyError && (
                  <div className="banner error" role="alert">
                    {keyError}
                  </div>
                )}
                <p className="set-foot">Click Change, then press the keys. A shortcut needs {isWindows() ? "Ctrl or Alt" : "⌘, Ctrl or Alt"} so it cannot stop a letter typing. Escape cancels.</p>
                <h3>Built in to the editor</h3>
                <table className="set-table">
                  <tbody>
                    {FIXED.map((f) => (
                      <tr key={f.label}>
                        <td>{f.label}</td>
                        <td>
                          <kbd className="set-kbd">{show(f.binding)}</kbd>
                        </td>
                      </tr>
                    ))}
                  </tbody>
                </table>
              </>
            )}
            {section === "queries" && (
              <>
                <h2>Queries and history</h2>
                <Row label="Errors while typing" note="The database parses each statement a moment after you stop typing, without running it, and marks syntax errors. The text of your statements is sent to the database you are connected to.">
                  {check("liveCheck", "Check statements as I type")}
                </Row>
                <Row label="Running a selection">{check("runSelection", "Run only the selected text when some is selected")}</Row>
                <Row label="New data sources" note="Each source can still change these under Advanced.">
                  <div className="set-checks">{check("newReadOnly", "Start in read-only mode")}</div>
                </Row>
                <Row label="Transactions" note="Manual: a console starts a transaction with its first statement and keeps it until you press Commit or Rollback. Not for read-only sources. MySQL commits by itself after a statement like CREATE TABLE.">
                  {pick("transaction", [["auto", "Auto-commit"], ["manual", "Manual commit"]])}
                </Row>
                <Row label="Isolation level" note="For manual transactions. SQLite has only one level.">
                  {pick("isolation", [["default", "The database's default"], ["read_committed", "Read committed"], ["repeatable_read", "Repeatable read"], ["serializable", "Serializable"]])}
                </Row>
                <Row label="Query timeout (seconds)" note="For new data sources.">{num("newTimeout", 5, 3600, 100)}</Row>
                <Row label="Rows to fetch" note="For new data sources. Also the page size in a console.">{num("newFetch", 100, 10000, 100)}</Row>
                <Row label="Database tools folder" note="Searched first for pg_dump and mysqldump when exporting a schema. Empty looks in the usual places.">
                  <TextInput value={draft.toolsDir} placeholder="/Applications/Postgres.app/Contents/Versions/latest/bin" spellCheck={false} onChange={(e) => set("toolsDir", e.target.value)} />
                </Row>
                <Row label="Keep history for" note="Older entries are deleted when you press Apply or OK, and each time the app starts.">
                  {pick("historyDays", [["7", "7 days"], ["30", "30 days"], ["90", "90 days"], ["365", "1 year"]])}
                </Row>
                <p className="set-foot">Statements that change data without a WHERE clause, and DROP or TRUNCATE, always ask first. That cannot be turned off.</p>
              </>
            )}
            {section === "ai" && <AiSettings />}
            {section === "updates" && (
              <>
                <h2>Updates</h2>
                <Row label="Version">RecordPro {version || "…"}</Row>
                <Row label="Checking" note="Looks at startup and every six hours while the app is open. Nothing is downloaded or installed until you choose to.">
                  {check("autoUpdate", "Check for updates automatically")}
                </Row>
                <Row label="Status">
                  <div className="set-update">
                    <span role="status">
                      {update.phase === "idle" && "Not checked yet."}
                      {update.phase === "checking" && "Checking…"}
                      {update.phase === "uptodate" && "RecordPro is up to date."}
                      {update.phase === "available" && `Version ${update.version} is available.`}
                      {update.phase === "downloading" && `Downloading ${update.version}…`}
                      {update.phase === "installed" && `Version ${update.version} is installed. Restarting…`}
                      {update.phase === "ready" && `Version ${update.version} is installed. Use Restart in the status bar when your work is saved.`}
                      {update.phase === "error" && `Could not update: ${update.message}`}
                    </span>
                    <span className="set-update-actions">
                      <Button onClick={() => void updater.checkNow()} disabled={update.phase === "checking" || update.phase === "downloading" || update.phase === "installed" || update.phase === "ready"}>
                        Check for updates
                      </Button>
                      {update.phase === "available" && (
                        <Button variant="primary" onClick={onInstall}>
                          Install and restart
                        </Button>
                      )}
                    </span>
                  </div>
                </Row>
                {update.phase === "available" && update.notes && <p className="set-foot">{update.notes}</p>}
              </>
            )}
            {section === "drivers" && (
              <>
                <h2>Drivers</h2>
                <table className="set-table">
                  <thead>
                    <tr>
                      <th>Driver</th>
                      <th>For</th>
                      <th>Library</th>
                      <th>Status</th>
                    </tr>
                  </thead>
                  <tbody>
                    {drivers.map(([name, note]) => (
                      <tr key={name}>
                        <td>{name}</td>
                        <td className="dim">{note}</td>
                        <td>{__DRIVERS__[name] ?? "—"}</td>
                        <td>Built in</td>
                      </tr>
                    ))}
                  </tbody>
                </table>
                <p className="set-foot">Drivers are part of the app, so there is nothing to download or update separately; a new version arrives with a new release of RecordPro.</p>
              </>
            )}
          </div>
        </div>
        <div className="dialog-foot">
          <Button
            onClick={() => {
              setDraft(DEFAULTS);
              flashDone({ text: "Defaults filled in. Apply or OK saves them.", draft: DEFAULTS });
            }}
          >
            Reset to defaults
          </Button>
          <span className="set-done" role="status">
            {done?.draft === draft && done.text}
          </span>
          <Button onClick={onClose}>Cancel</Button>
          <Button
            onClick={() => {
              saveSettings(draft);
              flashDone({ text: "Settings saved.", draft });
            }}
          >
            Apply
          </Button>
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
    </Dialog>
  );
}
