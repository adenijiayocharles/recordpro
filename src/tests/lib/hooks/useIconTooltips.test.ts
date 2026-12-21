// @vitest-environment jsdom
import { describe, expect, it } from "vitest";
import { addIconTooltip } from "@/lib/hooks/useIconTooltips";

const html = (s: string) => {
  const d = document.createElement("div");
  d.innerHTML = s;
  return d.firstElementChild as HTMLElement;
};

describe("addIconTooltip", () => {
  it("shows an icon button's accessible name", () => {
    const b = html('<button aria-label="Reload"><svg></svg></button>');
    expect(addIconTooltip(b.querySelector("svg"))).toBe(true);
    expect(b.getAttribute("title")).toBe("Reload");
  });
  it("leaves a title that is already there", () => {
    const b = html('<button aria-label="Settings" title="Settings (⌘,)"><svg></svg></button>');
    expect(addIconTooltip(b)).toBe(false);
    expect(b.getAttribute("title")).toBe("Settings (⌘,)");
  });
  it("skips buttons with visible text, or without a name", () => {
    expect(addIconTooltip(html('<button aria-label="Open">Open</button>'))).toBe(false);
    expect(addIconTooltip(html("<button><svg></svg></button>"))).toBe(false);
    expect(addIconTooltip(html("<p>hello</p>"))).toBe(false);
    expect(addIconTooltip(null)).toBe(false);
  });
});
