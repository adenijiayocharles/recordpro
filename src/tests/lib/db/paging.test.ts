import { describe, expect, it } from "vitest";
import { hasNext, rangeText } from "@/lib/db/paging";

const page = { skip: 0, count: 25, limit: 25, matched: 60, truncated: false };

describe("document paging", () => {
  it("has a next page until the matches run out", () => {
    expect(hasNext(page)).toBe(true);
    expect(hasNext({ ...page, skip: 50, count: 10 })).toBe(false);
    expect(hasNext({ ...page, skip: 35 })).toBe(false);
  });

  it("goes on after a page cut short for size", () => {
    expect(hasNext({ ...page, count: 3, truncated: true })).toBe(true);
  });

  it("guesses from a full page when there is no count", () => {
    expect(hasNext({ ...page, matched: null })).toBe(true);
    expect(hasNext({ ...page, matched: null, count: 24 })).toBe(false);
    expect(hasNext({ ...page, matched: null, count: 0 })).toBe(false);
  });

  it("writes the range", () => {
    expect(rangeText({ ...page, skip: 1000, matched: 4210 })).toBe("1,001–1,025 of 4,210");
    expect(rangeText({ ...page, matched: null })).toBe("1–25");
    expect(rangeText({ ...page, count: 0, matched: 0 })).toBe("0 of 0");
  });
});
