import type { MenuItem } from "@/components/common/ContextMenu";
import type { ColumnActionName } from "@/lib/types";

/** The Explorer's column items that change the table. A view's columns cannot be changed. */
export function columnActionItems(isView: boolean, readOnly: boolean, pick: (action: ColumnActionName) => void, blocked?: string): MenuItem[] {
  if (isView) return [];
  const why = blocked ?? (readOnly ? "This data source is read-only" : undefined);
  const off = why ? { disabled: true, hint: why } : {};
  return [
    { label: "Add index…", ...off, onSelect: () => pick("index") },
    { label: "Rename…", ...off, onSelect: () => pick("rename") },
    { label: "Drop column…", danger: true, ...off, onSelect: () => pick("drop") },
  ];
}
