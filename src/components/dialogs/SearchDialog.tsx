import { useEffect, useId, useMemo, useRef, useState } from "react";
import { Icon, PATHS } from "@/components/common/Icon";
import { KINDS, kindOf } from "@/lib/grid/columnKind";
import { SEARCH_TABS, buildIndex, pieces, search, type Hit, type SearchGroup, type SearchTab, type Target } from "@/lib/app/search";
import type { ConnectionConfig } from "@/lib/api";
import type { Conn } from "@/lib/types";
import { keys } from "@/lib/app/platform";

interface Props {
  conns: Conn[];
  saved: ConnectionConfig[];
  /** Whether a SQL data source is open, which the console, compare and diagram actions need. */
  sqlOpen: boolean;
  onOpen: (target: Target, shift: boolean) => void;
  onClose: () => void;
}

const GROUP_LABEL: Record<SearchGroup, string> = { tables: "Tables", columns: "Columns", files: "Files", actions: "Actions" };
const BOLT = "M13 2 4 14h7l-1 8 9-12h-7z";

function HitIcon({ hit }: { hit: Hit }) {
  if (hit.group === "columns") {
    const k = KINDS[kindOf(hit.target.kind === "column" ? hit.target.column : "", hit.type ?? "")];
    return <Icon d={k.path} size={16} color={k.color} />;
  }
  if (hit.group === "files") return <Icon d={PATHS.file} size={16} color="var(--k-e0af68)" />;
  if (hit.group === "actions") return <Icon d={BOLT} size={16} color="var(--k-bb9af7)" />;
  return <Icon d={hit.tableKind === "view" ? PATHS.view : PATHS.table} size={16} color="var(--k-7aa2f7)" />;
}

/** Search everywhere: tables, columns, files and actions, from one box. */
export function SearchDialog({ conns, saved, sqlOpen, onOpen, onClose }: Props) {
  const [query, setQuery] = useState("");
  const [tab, setTab] = useState<SearchTab>("all");
  const [cursor, setCursor] = useState(0);
  const titleId = useId();
  const listRef = useRef<HTMLDivElement>(null);

  const index = useMemo(() => buildIndex(conns, saved, sqlOpen), [conns, saved, sqlOpen]);
  const results = useMemo(() => search(index, query, tab), [index, query, tab]);
  const at = Math.min(cursor, Math.max(0, results.flat.length - 1));
  const sources = conns.length;

  useEffect(() => {
    listRef.current?.querySelector('[aria-selected="true"]')?.scrollIntoView({ block: "nearest" });
  }, [at, results]);

  const onKey = (e: React.KeyboardEvent) => {
    const n = results.flat.length;
    if (e.key === "Escape") {
      e.preventDefault();
      onClose();
    } else if (e.key === "ArrowDown" && n > 0) {
      e.preventDefault();
      setCursor((at + 1) % n);
    } else if (e.key === "ArrowUp" && n > 0) {
      e.preventDefault();
      setCursor((at - 1 + n) % n);
    } else if (e.key === "Enter" && n > 0) {
      e.preventDefault();
      onOpen(results.flat[at].target, e.shiftKey);
    } else if (e.key === "Tab") {
      // Tab and Shift-Tab step through All, Tables, Columns, Files and Actions.
      e.preventDefault();
      const i = SEARCH_TABS.findIndex((t) => t.id === tab);
      setTab(SEARCH_TABS[(i + (e.shiftKey ? -1 : 1) + SEARCH_TABS.length) % SEARCH_TABS.length].id);
      setCursor(0);
    }
  };

  return (
    <div className="overlay search-overlay" onMouseDown={(e) => e.target === e.currentTarget && onClose()}>
      <div className="search-dialog" role="dialog" aria-modal="true" aria-labelledby={titleId} onKeyDown={onKey}>
        <h1 id={titleId} className="sr-only">Search everywhere</h1>
        <div className="search-input-row">
          <Icon d={PATHS.search} size={18} color="var(--text-3)" />
          <input
            autoFocus
            type="search"
            aria-label="Search everywhere"
            placeholder="Search tables, columns, files and actions"
            spellCheck={false}
            value={query}
            onChange={(e) => (setQuery(e.target.value), setCursor(0))}
          />
          <kbd>Esc</kbd>
        </div>
        <div className="search-tabs" role="tablist">
          {SEARCH_TABS.map((t) => (
            <button key={t.id} type="button" role="tab" aria-selected={tab === t.id} className={tab === t.id ? "on" : ""} tabIndex={-1} onClick={() => (setTab(t.id), setCursor(0))}>
              {t.label}
            </button>
          ))}
        </div>
        <div className="search-results" role="listbox" aria-label="Results" ref={listRef}>
          {results.groups.map((g, gi) => (
            <div key={g.group} className="search-group">
              <div className="search-group-head">
                <span>{GROUP_LABEL[g.group]}</span>
                <span>{g.total > g.hits.length ? `${g.hits.length} of ${g.total}` : g.total}</span>
              </div>
              {g.hits.map((h, hi) => {
                // Its place among all the results on screen, which is what the arrow keys move through.
                const mine = results.groups.slice(0, gi).reduce((n, x) => n + x.hits.length, 0) + hi;
                return (
                  <div
                    key={`${g.group}:${h.label}:${h.detail}:${mine}`}
                    role="option"
                    aria-selected={mine === at}
                    className={"search-hit" + (mine === at ? " on" : "")}
                    onMouseMove={() => mine !== at && setCursor(mine)}
                    onClick={(e) => onOpen(h.target, e.shiftKey)}
                  >
                    <HitIcon hit={h} />
                    <span className="search-label">
                      {pieces(h.label, h.marks).map((p, i) => (p.on ? <b key={i}>{p.text}</b> : <span key={i}>{p.text}</span>))}
                    </span>
                    {h.tableKind && h.tableKind !== "table" && <span className="search-kind">{h.tableKind}</span>}
                    <span className="search-detail">{h.detail}</span>
                  </div>
                );
              })}
            </div>
          ))}
          {results.flat.length === 0 && (
            <p className="search-empty">
              {query.trim() ? `Nothing matches “${query.trim()}”.` : sources === 0 && tab !== "actions" && tab !== "files" ? "Connect to a data source to search its tables and columns." : "Nothing to show here."}
            </p>
          )}
        </div>
        <div className="search-foot">
          <span>↑↓ move</span>
          <span>↵ open</span>
          <span>{keys("Shift-Enter")} open structure</span>
          <span>⇥ next tab</span>
          <span className="search-count">Searching {sources} data {sources === 1 ? "source" : "sources"}</span>
        </div>
      </div>
    </div>
  );
}
