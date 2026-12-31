import { tint } from "@/lib/app/sourceColor";
import { useState } from "react";
import { ContextMenu, type MenuItem } from "@/components/common/ContextMenu";
import { Icon, PATHS } from "@/components/common/Icon";
import { neighbours } from "@/lib/app/tabs";
import type { Tab } from "@/lib/types";

const ICONS: Record<Tab["kind"], string> = {
  table: PATHS.table,
  console: PATHS.console,
  diagram: PATHS.diagram,
  compare: PATHS.compare,
  collection: PATHS.document,
  redis: PATHS.key,
  history: PATHS.history,
  routine: PATHS.console,
};

interface Props {
  tabs: Tab[];
  activeKey: string | null;
  onSelect: (key: string) => void;
  /** Close these tabs; if the open one goes, `keep` takes its place. */
  onClose: (keys: string[], keep?: string) => void;
  /** The colour of the data source a tab belongs to. */
  colorOf?: (tab: Tab) => string | undefined;
}

/** The row of open tabs, with a right-click menu to close one, the others, all, or those to either side. */
export function TabStrip({ tabs, activeKey, onSelect, onClose, colorOf }: Props) {
  const [menu, setMenu] = useState<{ x: number; y: number; key: string } | null>(null);

  const items = (key: string): MenuItem[] => {
    const { left, right, others } = neighbours(tabs, key);
    const none = (n: number) => (n === 0 ? "No tabs there" : undefined);
    return [
      { label: "Close", onSelect: () => onClose([key]) },
      { label: "Close other tabs", disabled: others.length === 0, hint: none(others.length), onSelect: () => onClose(others, key) },
      { label: "Close all tabs", onSelect: () => onClose(tabs.map((t) => t.key)) },
      { separator: true },
      { label: "Close tabs to the left", disabled: left.length === 0, hint: none(left.length), onSelect: () => onClose(left, key) },
      { label: "Close tabs to the right", disabled: right.length === 0, hint: none(right.length), onSelect: () => onClose(right, key) },
    ];
  };

  const onKeyDown = (e: React.KeyboardEvent<HTMLDivElement>) => {
    const buttons = [...e.currentTarget.querySelectorAll<HTMLElement>('[role="tab"]')];
    const at = buttons.indexOf(e.target as HTMLElement);
    const to = { ArrowRight: at + 1, ArrowLeft: at - 1 + tabs.length, Home: 0, End: tabs.length - 1 }[e.key];
    if (at < 0 || to === undefined) return;
    e.preventDefault();
    const next = to % tabs.length;
    buttons[next].focus();
    onSelect(tabs[next].key);
  };

  if (tabs.length === 0) return null;
  return (
    <div className="tabstrip" role="tablist" aria-label="Open tabs" onKeyDown={onKeyDown}>
      {tabs.map((t) => {
        const active = t.key === activeKey;
        return (
          <div
            key={t.key}
            className={"doc-tab" + (active ? " active" : "") + tint(colorOf?.(t)).className}
            style={tint(colorOf?.(t)).style}
            onContextMenu={(e) => {
              e.preventDefault();
              setMenu({ x: e.clientX, y: e.clientY, key: t.key });
            }}
            ref={active ? (el) => el?.scrollIntoView({ block: "nearest", inline: "nearest" }) : undefined}>
            <button type="button" role="tab" aria-selected={active} className="doc-tab-main" onClick={() => onSelect(t.key)}>
              <Icon d={ICONS[t.kind]} size={13} color="var(--text-3)" />
              {t.title}
            </button>
            <button type="button" className="doc-tab-close" aria-label={`Close ${t.title}`} onClick={() => onClose([t.key])}>
              <Icon d={PATHS.close} size={12} width={2.5} />
            </button>
          </div>
        );
      })}
      {menu && tabs.some((t) => t.key === menu.key) && <ContextMenu x={menu.x} y={menu.y} items={items(menu.key)} onClose={() => setMenu(null)} />}
    </div>
  );
}
