// @vitest-environment jsdom
import { describe, expect, it } from "vitest";
import { standaloneSvg } from "@/lib/db/svgExport";

const NS = "http://www.w3.org/2000/svg";

function sample() {
  const svg = document.createElementNS(NS, "svg");
  svg.setAttribute("width", "480");
  svg.setAttribute("height", "320");
  svg.setAttribute("viewBox", "0 0 960 640");
  const g = document.createElementNS(NS, "g");
  g.setAttribute("tabindex", "0");
  g.setAttribute("role", "button");
  g.setAttribute("opacity", "0.45");
  g.setAttribute("style", "cursor: pointer");
  const rect = document.createElementNS(NS, "rect");
  rect.setAttribute("fill", "var(--k-161920)");
  rect.setAttribute("stroke", "var(--k-2e333e)");
  const text = document.createElementNS(NS, "text");
  text.setAttribute("fill", "var(--k-e6e8ec)");
  text.textContent = "A <b> & c";
  g.append(rect, text);
  svg.append(g);
  return svg;
}
const colours: Record<string, string> = { "--k-161920": "#161920", "--k-2e333e": "#2e333e", "--k-e6e8ec": "#e6e8ec", "--panel": "#13161c" };
const resolve = (name: string) => colours[name] ?? "";

describe("standaloneSvg", () => {
  it("is a self-contained SVG at the size of the drawing, not the zoom", () => {
    const out = standaloneSvg(sample(), resolve, { width: 960, height: 640 });
    expect(out.startsWith('<svg xmlns="http://www.w3.org/2000/svg"')).toBe(true);
    expect(out).toContain('width="960"');
    expect(out).toContain('height="640"');
    expect(out).toContain('viewBox="0 0 960 640"');
  });

  it("replaces every CSS variable with its real colour", () => {
    const out = standaloneSvg(sample(), resolve, { width: 960, height: 640 });
    expect(out).not.toContain("var(");
    expect(out).toContain('fill="#161920"');
    expect(out).toContain('stroke="#2e333e"');
  });

  it("paints a background so it is readable on white", () => {
    const out = standaloneSvg(sample(), resolve, { width: 960, height: 640 });
    expect(out).toMatch(/<rect[^>]*width="100%"[^>]*fill="#13161c"/);
  });

  it("drops what only matters on screen: focus, roles, dimming, cursor", () => {
    const out = standaloneSvg(sample(), resolve, { width: 960, height: 640 });
    for (const bad of ["tabindex", "role=", "opacity", "cursor"]) expect(out).not.toContain(bad);
  });

  it("escapes text and leaves the live drawing alone", () => {
    const live = sample();
    const out = standaloneSvg(live, resolve, { width: 960, height: 640 });
    expect(out).toContain("A &lt;b&gt; &amp; c");
    expect(live.querySelector("rect")!.getAttribute("fill")).toBe("var(--k-161920)");
    expect(live.querySelector("g")!.getAttribute("tabindex")).toBe("0");
  });

  it("falls back to a neutral colour for a variable it cannot resolve", () => {
    const svg = sample();
    svg.querySelector("rect")!.setAttribute("fill", "var(--unknown)");
    expect(standaloneSvg(svg, resolve, { width: 1, height: 1 })).not.toContain("var(");
  });
});
