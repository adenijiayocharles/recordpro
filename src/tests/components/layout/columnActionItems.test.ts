import { describe, expect, it, vi } from "vitest";
import { columnActionItems } from "@/components/layout/columnActionItems";

describe("columnActionItems", () => {
  it("offers the three actions and says which was picked", () => {
    const pick = vi.fn();
    const items = columnActionItems(false, false, pick);
    expect(items.map((i) => "label" in i && i.label)).toEqual(["Add index…", "Rename…", "Drop column…"]);
    items.forEach((i) => "onSelect" in i && i.onSelect?.());
    expect(pick.mock.calls).toEqual([["index"], ["rename"], ["drop"]]);
  });
  it("offers nothing on a view", () => {
    expect(columnActionItems(true, false, vi.fn())).toEqual([]);
  });
  it("disables them on a read-only source", () => {
    for (const item of columnActionItems(false, true, vi.fn())) expect(item).toMatchObject({ disabled: true, hint: "This data source is read-only" });
  });
});
