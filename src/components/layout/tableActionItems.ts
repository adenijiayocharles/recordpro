import type { MenuItem } from "@/components/common/ContextMenu";

export type TableActionName = "rename" | "truncate" | "drop";

/** The Explorer's Rename, Truncate and Drop items. A view can only be dropped. */
export function tableActionItems(isView: boolean, readOnly: boolean, pick: (action: TableActionName) => void): MenuItem[] {
  const off = readOnly ? { disabled: true, hint: "This data source is read-only" } : {};
  const drop: MenuItem = { label: "Drop…", danger: true, ...off, onSelect: () => pick("drop") };
  if (isView) return [drop];
  return [
    { label: "Rename…", ...off, onSelect: () => pick("rename") },
    { label: "Truncate…", ...off, onSelect: () => pick("truncate") },
    drop,
  ];
}
