import { describe, expect, it } from "vitest";
import { nextTabIndex } from "@/lib/app/modalFocus";

describe("nextTabIndex", () => {
  it("wraps forwards and backwards", () => {
    expect(nextTabIndex(3, 2, false)).toBe(0);
    expect(nextTabIndex(3, 0, true)).toBe(2);
    expect(nextTabIndex(3, 1, false)).toBe(2);
    expect(nextTabIndex(3, 1, true)).toBe(0);
  });
  it("pulls focus in from outside the dialog", () => {
    expect(nextTabIndex(3, -1, false)).toBe(0);
    expect(nextTabIndex(3, -1, true)).toBe(2);
  });
  it("copes with nothing to focus", () => {
    expect(nextTabIndex(0, -1, false)).toBe(-1);
  });
});
