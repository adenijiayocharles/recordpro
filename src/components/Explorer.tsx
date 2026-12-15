import { useState } from "react";
import { Icon, PATHS } from "./Icon";
import { KINDS, kindOf } from "../lib/columnKind";
import type { TableInfo } from "../lib/api";
import type { Conn } from "../lib/types";

interface Props {
  conns: Conn[];
  activeTable: { connId: string; table: string } | null;
  onOpenTable: (connId: string, table: string) => void;
  onAdd: () => void;
  onDisconnect: (connId: string) => void;
}

function Chevron({ open }: { open: boolean }) {
  return (
    <span className={"chev" + (open ? " open" : "")}>
      <Icon d={PATHS.chevron} size={12} color="var(--text-3)" width={2.5} />
    </span>
  );
}

export function Explorer({ conns, activeTable, onOpenTable, onAdd, onDisconnect }: Props) {
  const [filter, setFilter] = useState("");
  // Nodes are open unless closed. Closed ids: "<conn>", "<conn>/tables", "<conn>/views".
  // Open tables are the opposite: a table's columns show only once it is in this set.
  const [closed, setClosed] = useState<Set<string>>(new Set());
  const [expanded, setExpanded] = useState<Set<string>>(new Set());

  const flip = (set: Set<string>, key: string) => {
    const next = new Set(set);
    if (!next.delete(key)) next.add(key);
    return next;
  };
  const toggleClosed = (key: string) => setClosed((s) => flip(s, key));
  const toggleExpanded = (key: string) => setExpanded((s) => flip(s, key));

  const needle = filter.trim().toLowerCase();
  const filtering = needle !== "";

  return (
    <nav className="explorer" aria-label="Database explorer">
      <div className="explorer-head">
        <span className="section-label">Database Explorer</span>
        <button type="button" className="icon-btn small" aria-label="Add data source" onClick={onAdd}>
          <Icon d={PATHS.plus} size={16} />
        </button>
      </div>
      <input
        type="text"
        className="filter"
        aria-label="Filter objects"
        placeholder="Filter"
        value={filter}
        onChange={(e) => setFilter(e.target.value)}
      />
      <div className="tree" role="tree">
        {conns.map((conn) => {
          const connOpen = filtering || !closed.has(conn.id);
          const match = (t: TableInfo) => !filtering || t.name.toLowerCase().includes(needle);
          const groups = [
            { key: "tables", label: "tables", items: conn.schema.tables.filter((t) => t.kind === "table" && match(t)) },
            { key: "views", label: "views", items: conn.schema.tables.filter((t) => t.kind === "view" && match(t)) },
          ];
          return (
            <div key={conn.id} role="none">
              <div className="row conn-row" role="treeitem" aria-expanded={connOpen}>
                <button type="button" className="row-main" onClick={() => toggleClosed(conn.id)}>
                  <Chevron open={connOpen} />
                  <Icon d={PATHS.database} size={14} color="#7AA2F7" />
                  <span className="conn-name">{conn.name}</span>
                  <span className="count">{conn.version}</span>
                </button>
                <button
                  type="button"
                  className="row-action"
                  aria-label={`Disconnect ${conn.name}`}
                  title="Disconnect"
                  onClick={() => onDisconnect(conn.id)}
                >
                  <Icon d={PATHS.disconnect} size={14} />
                </button>
              </div>
              {connOpen &&
                groups.map((g) => {
                  if (g.items.length === 0 && (g.key === "views" || filtering)) return null;
                  const gKey = `${conn.id}/${g.key}`;
                  const gOpen = filtering || !closed.has(gKey);
                  return (
                    <div key={g.key} role="none">
                      <button
                        type="button"
                        className="row folder"
                        role="treeitem"
                        aria-expanded={gOpen}
                        onClick={() => toggleClosed(gKey)}
                      >
                        <Chevron open={gOpen} />
                        <span>{g.label}</span>
                        <span className="count">{g.items.length}</span>
                      </button>
                      {gOpen &&
                        g.items.map((t) => {
                          const tKey = `${conn.id}/${t.name}`;
                          const tOpen = expanded.has(tKey);
                          const active = activeTable?.connId === conn.id && activeTable.table === t.name;
                          return (
                            <div key={t.name} role="none">
                              <div className={"row table-row" + (active ? " active" : "")} role="treeitem" aria-expanded={tOpen} aria-selected={active}>
                                <button
                                  type="button"
                                  className="twisty"
                                  aria-label={`${tOpen ? "Hide" : "Show"} columns of ${t.name}`}
                                  onClick={() => toggleExpanded(tKey)}
                                >
                                  <Chevron open={tOpen} />
                                </button>
                                <button type="button" className="row-main" onClick={() => onOpenTable(conn.id, t.name)}>
                                  <Icon d={t.kind === "view" ? PATHS.view : PATHS.table} size={14} color="var(--text-3)" />
                                  <span className="ellipsis">{t.name}</span>
                                </button>
                              </div>
                              {tOpen && (
                                <div className="cols" role="group">
                                  {t.columns.map((c) => {
                                    const kind = KINDS[kindOf(c.name, c.data_type)];
                                    return (
                                      <div
                                        key={c.name}
                                        className="col-row"
                                        role="treeitem"
                                        style={{ color: c.primary_key ? "#E0AF68" : c.foreign_key ? "#7AA2F7" : "var(--text-2)" }}
                                        title={`${c.name} · ${c.data_type || "any type"} · ${kind.label}`}
                                      >
                                        <span className="col-name">
                                          <Icon d={kind.path} size={13} color={kind.color} width={1.8} />
                                          <span className="ellipsis">{c.name}</span>
                                          {c.foreign_key && <span className="fk">FK</span>}
                                        </span>
                                        <span className="col-type">{c.data_type.toLowerCase()}</span>
                                      </div>
                                    );
                                  })}
                                </div>
                              )}
                            </div>
                          );
                        })}
                    </div>
                  );
                })}
            </div>
          );
        })}
        {filtering && conns.every((c) => !c.schema.tables.some((t) => t.name.toLowerCase().includes(needle))) && (
          <p className="tree-empty">Nothing matches “{filter}”.</p>
        )}
      </div>
    </nav>
  );
}
