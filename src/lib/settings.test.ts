import { describe, expect, it } from "vitest";
import { DEFAULTS, sanitize } from "./settings";

describe("sanitize", () => {
  it("gives the defaults for nothing or nonsense", () => {
    expect(sanitize(null)).toEqual(DEFAULTS);
    expect(sanitize("x")).toEqual(DEFAULTS);
    expect(sanitize([])).toEqual(DEFAULTS);
  });
  it("keeps good values", () => {
    const s = sanitize({ editorSize: 16, indentWith: "tabs", nullText: "", accent: "#9ece6a" });
    expect(s).toMatchObject({ editorSize: 16, indentWith: "tabs", nullText: "", accent: "#9ece6a" });
  });
  it("checks theme and history length", () => {
    expect(sanitize({ theme: "light", historyDays: 30 })).toMatchObject({ theme: "light", historyDays: 30 });
    expect(sanitize({ theme: "blue", historyDays: 0 })).toMatchObject({ theme: "dark", historyDays: 90 });
  });
  it("clamps numbers and drops unknown choices", () => {
    const s = sanitize({ editorSize: 999, editorLine: -3, indentSize: "4", accent: "red; background:url(x)", editorFont: "Comic Sans" });
    expect(s.editorSize).toBe(24);
    expect(s.editorLine).toBe(14);
    expect(s.indentSize).toBe(DEFAULTS.indentSize);
    expect(s.accent).toBe(DEFAULTS.accent);
    expect(s.editorFont).toBe(DEFAULTS.editorFont);
  });
});
