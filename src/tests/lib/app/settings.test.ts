import { describe, expect, it } from "vitest";
import { DEFAULTS, sanitize } from "@/lib/app/settings";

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
  it("keeps a known app font and drops others", () => {
    expect(sanitize({ appFont: "Georgia" })).toMatchObject({ appFont: "Georgia" });
    expect(sanitize({ appFont: "Comic Sans" })).toMatchObject({ appFont: "System" });
  });
  it("keeps a database tools folder only as short, trimmed text", () => {
    expect(sanitize({ toolsDir: "  /opt/pg/bin " })).toMatchObject({ toolsDir: "/opt/pg/bin" });
    expect(sanitize({ toolsDir: 7 })).toMatchObject({ toolsDir: "" });
    expect(sanitize({ toolsDir: "x".repeat(2000) })).toMatchObject({ toolsDir: "" });
  });
  it("checks theme and history length", () => {
    expect(sanitize({ theme: "light", historyDays: 30 })).toMatchObject({ theme: "light", historyDays: 30 });
    expect(sanitize({ theme: "blue", historyDays: 0 })).toMatchObject({ theme: "dark", historyDays: 90 });
    expect(sanitize({ theme: "black" })).toMatchObject({ theme: "black" });
  });
  it("clamps numbers and drops unknown choices", () => {
    const s = sanitize({ editorSize: 999, editorLine: -3, indentSize: "4", accent: "red; background:url(x)", editorFont: "Comic Sans" });
    expect(s.editorSize).toBe(24);
    expect(s.editorLine).toBe(14);
    expect(s.indentSize).toBe(DEFAULTS.indentSize);
    expect(s.accent).toBe(DEFAULTS.accent);
    expect(s.editorFont).toBe(DEFAULTS.editorFont);
  });
  it("keeps valid shortcuts and drops bad or clashing ones", () => {
    expect(sanitize({ keys: { run: "Mod-r" } }).keys).toEqual({ run: "Mod-r" });
    expect(sanitize({ keys: { run: "r" } }).keys).toEqual({});
    expect(sanitize({ keys: { nope: "Mod-r" } }).keys).toEqual({});
    // Two actions on one shortcut, or one on another's default, resets them all.
    expect(sanitize({ keys: { run: "Mod-x", history: "Mod-x" } }).keys).toEqual({});
    expect(sanitize({ keys: { run: "Mod-," } }).keys).toEqual({});
  });
  it("checks the new choices and ranges", () => {
    const s = sanitize({ numberFormat: "xx", ruler: 500, decimals: 2, rowHeight: "tall", keywordCase: "asis", newFetch: 1 });
    expect(s).toMatchObject({ numberFormat: "en", ruler: 200, decimals: 2, rowHeight: "tall", keywordCase: "upper", newFetch: 100 });
  });
});

describe("autoUpdate", () => {
  it("is on by default", () => {
    expect(DEFAULTS.autoUpdate).toBe(true);
  });
  it("keeps false and drops anything that is not true or false", () => {
    expect(sanitize({ autoUpdate: false }).autoUpdate).toBe(false);
    expect(sanitize({ autoUpdate: "no" }).autoUpdate).toBe(true);
  });
});
