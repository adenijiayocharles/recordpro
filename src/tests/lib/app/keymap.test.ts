import { describe, expect, it } from "vitest";
import { bindingFromEvent, bindingFor, conflict, matches, normalize, show, validBinding } from "@/lib/app/keymap";

const ev = (key: string, o: Partial<KeyboardEvent> = {}) => ({ key, metaKey: false, ctrlKey: false, altKey: false, shiftKey: false, ...o });

describe("bindingFromEvent", () => {
  it("builds a binding with Mod for the command key on a Mac", () => {
    expect(bindingFromEvent(ev("Enter", { metaKey: true }), true)).toBe("Mod-Enter");
    expect(bindingFromEvent(ev("H", { metaKey: true, shiftKey: true }), true)).toBe("Mod-Shift-h");
    expect(bindingFromEvent(ev("h", { ctrlKey: true }), false)).toBe("Mod-h");
  });
  it("ignores a lone modifier and a plain key", () => {
    expect(bindingFromEvent(ev("Meta", { metaKey: true }), true)).toBeNull();
    expect(bindingFromEvent(ev("a"), true)).toBeNull();
    expect(bindingFromEvent(ev("A", { shiftKey: true }), true)).toBeNull();
  });
});

describe("bindings", () => {
  it("matches whatever the modifier order", () => {
    expect(normalize("Shift-Mod-h")).toBe("Mod-Shift-h");
    expect(matches(ev("h", { metaKey: true, shiftKey: true }), "Shift-Mod-H", true)).toBe(true);
  });
  it("validates what a file may hold", () => {
    expect(validBinding("Mod-Shift-h")).toBe(true);
    expect(validBinding("Mod-,")).toBe(true);
    expect(validBinding("h")).toBe(false);
    expect(validBinding("Shift-h")).toBe(false);
    expect(validBinding("Banana-h")).toBe(false);
    expect(validBinding(5)).toBe(false);
    expect(validBinding("Shift-Mod-h")).toBe(false); // not in canonical order
  });
  it("shows Mac glyphs or plain words", () => {
    expect(show("Mod-Shift-h", true)).toBe("⇧⌘H");
    expect(show("Mod-Enter", true)).toBe("⌘↵");
    expect(show("Mod-Enter", false)).toBe("Ctrl+↵");
  });
  it("uses the default until one is saved, and spots clashes", () => {
    expect(bindingFor("run", {})).toBe("Mod-Enter");
    expect(bindingFor("run", { run: "Mod-r" })).toBe("Mod-r");
    expect(conflict("run", "Mod-,", {})).toBe("Open Settings");
    expect(conflict("run", "Mod-z", {})).toBe("Undo");
    expect(conflict("run", "Mod-r", {})).toBeNull();
    expect(conflict("settings", "Mod-,", {})).toBeNull();
  });
});
