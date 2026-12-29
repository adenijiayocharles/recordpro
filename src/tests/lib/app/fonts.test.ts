// @vitest-environment jsdom
import { afterEach, describe, expect, it, vi } from "vitest";
import { appFonts, editorFonts } from "@/lib/app/fonts";
import { DEFAULTS, applyToPage, sanitize } from "@/lib/app/settings";
import main from "@/main.tsx?raw";

afterEach(() => vi.restoreAllMocks());
const system = (mac: boolean) => vi.spyOn(navigator, "userAgent", "get").mockReturnValue(mac ? "Macintosh; Intel Mac OS X" : "Windows NT 10.0");
const names = (list: [string, string][]) => list.map(([name]) => name);

describe("font choices", () => {
  it("are all bundled or the system's own away from a Mac", () => {
    system(false);
    expect(names(appFonts())).toEqual(["System", "Inter", "Arimo", "Nunito Sans", "Gelasio"]);
    expect(names(editorFonts())).toEqual(["JetBrains Mono", "Source Code Pro", "Fira Code"]);
    expect(appFonts()[0][1]).toBe("System");
  });

  it("include Apple's own on a Mac", () => {
    system(true);
    expect(names(appFonts())).toContain("Avenir Next");
    expect(names(editorFonts())).toEqual(["JetBrains Mono", "Source Code Pro", "Fira Code", "SF Mono", "Menlo"]);
    expect(appFonts()[0][1]).toBe("System (SF Pro)");
  });

  it("fall back to the default when a saved one is not on this system", () => {
    system(false);
    expect(sanitize({ appFont: "Georgia", editorFont: "Menlo" })).toMatchObject({ appFont: DEFAULTS.appFont, editorFont: DEFAULTS.editorFont });
    expect(sanitize({ appFont: "Gelasio", editorFont: "Fira Code" })).toMatchObject({ appFont: "Gelasio", editorFont: "Fira Code" });
    system(true);
    expect(sanitize({ appFont: "Georgia", editorFont: "Menlo" })).toMatchObject({ appFont: "Georgia", editorFont: "Menlo" });
  });

  it("ask for every bundled font by the name it is bundled under, and load it", () => {
    const page = document.documentElement.style;
    for (const [font, pkg] of [["JetBrains Mono", "jetbrains-mono"], ["Source Code Pro", "source-code-pro"], ["Fira Code", "fira-code"]] as const) {
      applyToPage({ ...DEFAULTS, editorFont: font });
      expect(page.getPropertyValue("--editor-font")).toContain(`"${font} Variable"`);
      expect(main).toContain(`@fontsource-variable/${pkg}`);
    }
    for (const [font, pkg] of [["Inter", "inter"], ["Arimo", "arimo"], ["Nunito Sans", "nunito-sans"], ["Gelasio", "gelasio"]] as const) {
      applyToPage({ ...DEFAULTS, appFont: font });
      expect(page.getPropertyValue("--font-ui")).toContain(`"${font} Variable"`);
      expect(main).toContain(`@fontsource-variable/${pkg}`);
    }
  });
});
