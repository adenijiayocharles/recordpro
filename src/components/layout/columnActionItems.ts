import type { MenuItem } from "@/components/common/ContextMenu";
import type { ColumnActionName } from "@/lib/types";

/** The Explorer's column items that change the table. A view's columns cannot be changed. */
export function columnActionItems(isView: boolean, readOnly: boolean, pick: (action: ColumnActionName) => void): MenuItem[] {
  if (isView) return [];
  const off = readOnly ? { disabled: true, hint: "This data source is read-only" } : {};
  return [
    { label: "Add index…", ...off, onSelect: () => pick("index") },
    { label: "Rename…", ...off, onSelect: () => pick("rename") },
    { label: "Drop column…", danger: true, ...off, onSelect: () => pick("drop") },
  ];
}
