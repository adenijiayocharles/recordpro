import { describe, expect, it } from "vitest";
import { cutText, formatBool, formatDateTime, formatNumber } from "./format";

describe("formatNumber", () => {
  it("groups in each style", () => {
    expect(formatNumber("1234567.5", "en", -1)).toBe("1,234,567.5");
    expect(formatNumber(1234.5, "de", -1)).toBe("1.234,5");
    expect(formatNumber("1234.50", "fr", -1)).toBe("1 234,50");
    expect(formatNumber("-1234", "raw", -1)).toBe("-1234");
  });
  it("sets the decimal places and rounds half up with a carry", () => {
    expect(formatNumber("12.5", "en", 2)).toBe("12.50");
    expect(formatNumber("12.345", "en", 2)).toBe("12.35");
    expect(formatNumber("9.995", "en", 2)).toBe("10.00");
    expect(formatNumber("0.5", "en", 0)).toBe("1");
    expect(formatNumber("-2.5", "en", 0)).toBe("-3");
  });
  it("never loses digits of a long decimal", () => {
    expect(formatNumber("12345678901234567890.123456789", "en", -1)).toBe("12,345,678,901,234,567,890.123456789");
  });
  it("leaves non-numbers alone", () => {
    expect(formatNumber("abc", "en", 2)).toBe("abc");
    expect(formatNumber("1e5", "en", 2)).toBe("1e5");
    expect(formatNumber("007", "en", -1)).toBe("007");
  });
});

describe("formatDateTime", () => {
  it("reorders dates", () => {
    expect(formatDateTime("2026-12-13", "dmy", "24")).toBe("13/12/2026");
    expect(formatDateTime("2026-12-13", "mdy", "24")).toBe("12/13/2026");
    expect(formatDateTime("2026-12-13", "iso", "24")).toBe("2026-12-13");
  });
  it("keeps the zone and fraction, and switches the clock", () => {
    expect(formatDateTime("2026-12-13 15:04:05.123+02", "iso", "12")).toBe("2026-12-13 3:04:05.123 PM+02");
    expect(formatDateTime("2026-12-13T00:30:00Z", "dmy", "12")).toBe("13/12/2026 12:30:00 AM" + "Z");
    expect(formatDateTime("09:05", "iso", "12")).toBe("9:05 AM");
  });
  it("leaves things that are not dates", () => {
    expect(formatDateTime("2026-13-45", "dmy", "24")).toBe("2026-13-45");
    expect(formatDateTime("hello", "dmy", "24")).toBe("hello");
    expect(formatDateTime("2026-12-13 25:00:00", "dmy", "24")).toBe("2026-12-13 25:00:00");
  });
});

describe("formatBool", () => {
  it("recognises booleans only", () => {
    expect(formatBool(true, "mark")).toBe("✓");
    expect(formatBool("f", "bit")).toBe("0");
    expect(formatBool(1, "text")).toBe("true");
    expect(formatBool("yes", "text")).toBeNull();
    expect(formatBool(2, "text")).toBeNull();
  });
});

describe("cutText", () => {
  it("cuts on characters, not bytes", () => {
    expect(cutText("héllo", 10)).toBe("héllo");
    expect(cutText("😀😀😀😀", 2)).toBe("😀😀…");
  });
});
