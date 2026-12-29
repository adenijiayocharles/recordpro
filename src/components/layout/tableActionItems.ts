import type { MenuItem } from "@/components/common/ContextMenu";

export type TableActionName = "rename" | "truncate" | "drop";

/** The Explorer's Rename, Truncate and Drop items. A view can only be dropped. */
export function tableActionItems(isView: boolean, readOnly: boolean, pick: (action: TableActionName) => void, blocked?: string): MenuItem[] {
  const why = blocked ?? (readOnly ? "This data source is read-only" : undefined);
  const off = why ? { disabled: true, hint: why } : {};
  const drop: MenuItem = { label: "Drop…", danger: true, ...off, onSelect: () => pick("drop") };
  if (isView) return [drop];
  return [
    { label: "Rename…", ...off, onSelect: () => pick("rename") },
    { label: "Truncate…", ...off, onSelect: () => pick("truncate") },
    drop,
  ];
}
