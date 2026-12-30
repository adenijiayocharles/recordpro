// @vitest-environment jsdom
import { afterEach, describe, expect, it, vi } from "vitest";

const setZoom = vi.fn((_scale: number) => Promise.resolve());
vi.mock("@tauri-apps/api/webview", () => ({ getCurrentWebview: () => ({ setZoom }) }));
import { ACCENTS, applyToPage, DEFAULTS, sanitize, stepZoom } from "@/lib/app/settings";

const css = (name: string) => document.documentElement.style.getPropertyValue(name);
const luminance = (hex: string) => {
  const [r, g, b] = [1, 3, 5].map((i) => parseInt(hex.slice(i, i + 2), 16) / 255).map((c) => (c <= 0.04045 ? c / 12.92 : ((c + 0.055) / 1.055) ** 2.4));
  return 0.2126 * r + 0.7152 * g + 0.0722 * b;
};
const contrast = (a: string, b: string) => {
  const [hi, lo] = [luminance(a), luminance(b)].sort((x, y) => y - x);
  return (hi + 0.05) / (lo + 0.05);
};

afterEach(() => vi.unstubAllGlobals());

describe("accent colours", () => {
  it("can all be read as text on the light theme, and behind its white text", () => {
    for (const accent of ACCENTS) {
      applyToPage({ ...DEFAULTS, theme: "light", accent });
      // The light theme's panels, from white to the greyest one that carries text.
      for (const surface of ["#ffffff", "#f6f7f9", "#f1f3f6"]) expect(contrast(css("--accent"), surface), `${accent} on ${surface}`).toBeGreaterThanOrEqual(4.5);
      expect(css("--on-accent")).toBe("#ffffff");
    }
  });

  it("stay as picked on the dark themes", () => {
    applyToPage({ ...DEFAULTS, theme: "light" });
    applyToPage({ ...DEFAULTS, theme: "dark" });
    expect(css("--accent")).toBe(DEFAULTS.accent);
    expect(css("--on-accent")).toBe("");
  });
});

describe("interface size", () => {
  it("steps between the sizes offered and stops at the ends", () => {
    expect(stepZoom(100, 1)).toBe(110);
    expect(stepZoom(100, -1)).toBe(90);
    expect(stepZoom(150, 1)).toBe(150);
    expect(stepZoom(90, -1)).toBe(90);
  });

  it("keeps only a size it offers", () => {
    expect(sanitize({ zoom: 125 }).zoom).toBe(125);
    expect(sanitize({ zoom: 400 }).zoom).toBe(100);
  });

  it("zooms the window, only inside the desktop app", async () => {
    applyToPage({ ...DEFAULTS, zoom: 125 });
    await Promise.resolve();
    expect(setZoom).not.toHaveBeenCalled();
    vi.stubGlobal("__TAURI_INTERNALS__", {});
    applyToPage({ ...DEFAULTS, zoom: 125 });
    await vi.waitFor(() => expect(setZoom).toHaveBeenCalledWith(1.25));
  });
});
