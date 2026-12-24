import { describe, expect, it, vi } from "vitest";
import { tableActionItems } from "@/components/layout/tableActionItems";
import type { MenuItem } from "@/components/common/ContextMenu";

const labels = (items: MenuItem[]) => items.map((i) => ("label" in i ? i.label : "-"));

describe("table action menu items", () => {
  it("offers all three on a table and passes the one picked", () => {
    const pick = vi.fn();
    const items = tableActionItems(false, false, pick);
    expect(labels(items)).toEqual(["Rename…", "Truncate…", "Drop…"]);
    for (const i of items) if ("onSelect" in i) i.onSelect?.();
    expect(pick.mock.calls.flat()).toEqual(["rename", "truncate", "drop"]);
  });
  it("offers only Drop on a view", () => {
    expect(labels(tableActionItems(true, false, vi.fn()))).toEqual(["Drop…"]);
  });
  it("is disabled with a reason on a read-only source", () => {
    for (const i of tableActionItems(false, true, vi.fn())) expect(i).toMatchObject({ disabled: true, hint: "This data source is read-only" });
  });
});
