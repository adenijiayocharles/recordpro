import { describe, expect, it } from "vitest";
import { cellColor, cellText } from "@/lib/grid/cellDisplay";
import { DEFAULTS } from "@/lib/app/settings";
import type { ColumnInfo } from "@/lib/api";

const col = (over: Partial<ColumnInfo>): ColumnInfo => ({ name: "c", data_type: "TEXT", nullable: true, primary_key: false, ...over }) as ColumnInfo;

describe("cellText", () => {
  it("shows plain text and numbers as they are", () => {
    expect(cellText("hello", "text", col({}), DEFAULTS)).toBe("hello");
    expect(cellText(42, "text", col({}), DEFAULTS)).toBe("42");
  });
  it("shows booleans the way the setting says", () => {
    const bool = col({ data_type: "boolean" });
    expect(cellText(true, "text", bool, { ...DEFAULTS, boolAs: "mark" })).toBe("✓");
    expect(cellText("f", "text", bool, { ...DEFAULTS, boolAs: "bit" })).toBe("0");
    expect(cellText(true, "text", bool, { ...DEFAULTS, boolAs: "text" })).toBe("true");
  });
});

describe("cellColor", () => {
  it("colours integers, and makes keys and names stand out", () => {
    expect(cellColor("int", col({}))).toBe("var(--k-ff9e64)");
    expect(cellColor("text", col({ primary_key: true }))).toBe("var(--text)");
    expect(cellColor("text", col({ name: "name" }))).toBe("var(--text)");
    expect(cellColor("text", col({}))).toBe("var(--text-2)");
  });
});
