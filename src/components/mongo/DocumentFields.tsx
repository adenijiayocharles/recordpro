import { describe } from "@/lib/db/ejson";
import { Icon, PATHS } from "@/components/common/Icon";

/** The fields of one document as a tree: nested objects and arrays open and close, and each value is coloured by its type. */
export function DocumentFields({ value, depth, path, open, onToggle }: { value: unknown; depth: number; path: string; open: Set<string>; onToggle: (path: string) => void }) {
  return (
    <>
      {(describe(value).entries ?? []).map(([key, item]) => {
        const d = describe(item);
        const child = `${path}/${key}`;
        const expanded = open.has(child);
        return (
          <div key={key}>
            <div className="doc-field" style={{ paddingLeft: 14 + depth * 20 }}>
              {d.entries ? (
                <button type="button" className="doc-twisty" aria-label={`${expanded ? "Collapse" : "Expand"} ${key}`} aria-expanded={expanded} onClick={() => onToggle(child)}>
                  <span className={"chev" + (expanded ? " open" : "")}>
                    <Icon d={PATHS.chevron} size={10} width={2.5} />
                  </span>
                </button>
              ) : (
                <span className="doc-twisty" />
              )}
              <span className="ej-key">{key}</span>
              <span className={"doc-value ej-" + d.kind}>{d.text}</span>
              <span className="doc-type">{d.type}</span>
            </div>
            {d.entries && expanded && <DocumentFields value={item} depth={depth + 1} path={child} open={open} onToggle={onToggle} />}
          </div>
        );
      })}
    </>
  );
}
