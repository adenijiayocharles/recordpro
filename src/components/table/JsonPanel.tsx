import { useRef, useState } from "react";
import { Button } from "@/components/common/ui";
import { Icon } from "@/components/common/Icon";
import { copyText } from "@/lib/app/clipboard";
import { useFlash } from "@/lib/hooks/useFlash";
import { HIGHLIGHT_LIMIT, highlightJson, jsonProblem, layoutJson, openJson } from "@/lib/grid/jsonText";
import { keys } from "@/lib/app/platform";

interface Props {
  /** The column and the row, as the heading. */
  title: string;
  subtitle: string;
  /** The cell's current value (with pending edits applied); null is NULL. */
  value: string | null;
  /** False for a grid that cannot be edited, or a row marked for deletion. */
  canEdit: boolean;
  /** Queues the new value as a pending edit; null sets NULL. */
  onApply: (text: string | null) => void;
  onClose: () => void;
}

/** A cell's JSON in a side panel: laid out, checked as you type, and editable. */
export function JsonPanel({ title, subtitle, value, canEdit, onApply, onClose }: Props) {
  const [text, setText] = useState(() => openJson(value));
  const [copied, flashCopied] = useFlash<boolean>();
  const shown = useRef<HTMLPreElement>(null);
  const problem = jsonProblem(text);
  // Layout does not count as a change: only the data does.
  const same = problem === null && value !== null && layoutJson(text, null) === layoutJson(value, null);
  const dirty = text !== openJson(value);

  return (
    <aside className="json-panel" aria-label={`JSON of ${title}`}>
      <div className="json-head">
        <div className="json-titles">
          <strong className="ellipsis">{title}</strong>
          <span className="json-sub ellipsis">{subtitle}</span>
        </div>
        <button type="button" className="icon-btn" aria-label="Close JSON view" title="Close (Esc)" onClick={onClose}>
          <Icon d="M6 6l12 12M18 6 6 18" size={14} />
        </button>
      </div>
      <div className="json-tools">
        <Button type="button" disabled={problem !== null} onClick={() => setText(layoutJson(text, 2))}>
          Format
        </Button>
        <Button type="button" disabled={problem !== null} onClick={() => setText(layoutJson(text, null))}>
          Compact
        </Button>
        <Button type="button" onClick={() => void copyText(text).then((ok) => ok && flashCopied(true))}>
          {copied ? "Copied" : "Copy"}
        </Button>
        <div className="grow" />
        {value === null && <span className="json-null">NULL</span>}
      </div>
      <div className="json-edit">
        {text.length <= HIGHLIGHT_LIMIT && (
          <pre className="json-text json-hl mono" aria-hidden="true" ref={shown}>
            {highlightJson(text).map((t, i) => (
              <span key={i} className={`jt-${t.kind}`}>
                {t.text}
              </span>
            ))}
            {"\n"}
          </pre>
        )}
        <textarea
          className={"json-text json-input mono" + (text.length <= HIGHLIGHT_LIMIT ? " layered" : "")}
          aria-label="JSON"
          aria-invalid={problem !== null || undefined}
          spellCheck={false}
          autoFocus
          readOnly={!canEdit}
          value={text}
          placeholder={value === null ? "NULL" : undefined}
          onChange={(e) => setText(e.target.value)}
          onScroll={(e) => {
            if (shown.current) {
              shown.current.scrollTop = e.currentTarget.scrollTop;
              shown.current.scrollLeft = e.currentTarget.scrollLeft;
            }
          }}
          onKeyDown={(e) => {
            if (e.key === "Escape") onClose();
            if ((e.metaKey || e.ctrlKey) && e.key === "Enter" && canEdit && problem === null && !same) onApply(text.trim());
          }}
        />
      </div>
      <div className={"json-status" + (problem && text.trim() ? " bad" : "")} role="status">
        {!canEdit ? "Read only" : problem && text.trim() ? problem : problem ? "Nothing to apply" : same ? "No changes" : dirty ? "Valid JSON. Not applied yet." : "Valid JSON"}
      </div>
      {canEdit && (
        <div className="json-foot">
          <Button type="button" disabled={value === null} onClick={() => onApply(null)} title="Queue a change that sets this cell to NULL">
            Set NULL
          </Button>
          <div className="grow" />
          <Button type="button" variant="primary" disabled={problem !== null || same} onClick={() => onApply(text.trim())} title={`Adds the change to the pending changes (${keys("Mod-Enter")}). Nothing is saved until you review and commit them.`}>
            Apply
          </Button>
        </div>
      )}
    </aside>
  );
}
