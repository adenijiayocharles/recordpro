/** Colours a variable cannot be resolved to still need to show, so they fall back to a mid grey. */
const FALLBACK = "#7d8491";

/** Attributes that only matter on screen: focus, accessibility roles, selection dimming and the pointer. */
const SCREEN_ONLY = ["tabindex", "role", "aria-pressed", "aria-label", "aria-live", "opacity"];

/**
 * A copy of a drawing that stands on its own: CSS variables are replaced by their real colours (a file opened
 * elsewhere has no page to read them from), screen-only attributes are dropped, and a background is painted behind
 * it. The live drawing is not touched. `size` is the drawing's own size, not the zoomed one.
 */
export function standaloneSvg(svg: SVGSVGElement, resolve: (cssVar: string) => string, size: { width: number; height: number }): string {
  const copy = svg.cloneNode(true) as SVGSVGElement;
  const fix = (value: string) => value.replace(/var\((--[\w-]+)(?:\s*,\s*([^)]+))?\)/g, (_m, name: string, fb?: string) => resolve(name) || fb?.trim() || FALLBACK);

  for (const el of [copy, ...copy.querySelectorAll("*")]) {
    for (const a of [...el.attributes]) {
      if (SCREEN_ONLY.includes(a.name)) el.removeAttribute(a.name);
      else if (a.value.includes("var(")) el.setAttribute(a.name, fix(a.value));
    }
    const style = el.getAttribute("style");
    if (style !== null) {
      const cleaned = fix(style)
        .split(";")
        .filter((d) => d.trim() && !/^\s*(cursor|opacity)\s*:/.test(d))
        .join(";");
      if (cleaned) el.setAttribute("style", cleaned);
      else el.removeAttribute("style");
    }
  }

  const NS = "http://www.w3.org/2000/svg";
  copy.setAttribute("xmlns", NS);
  copy.setAttribute("width", String(size.width));
  copy.setAttribute("height", String(size.height));
  copy.setAttribute("viewBox", `0 0 ${size.width} ${size.height}`);
  const bg = copy.ownerDocument.createElementNS(NS, "rect");
  bg.setAttribute("width", "100%");
  bg.setAttribute("height", "100%");
  bg.setAttribute("fill", resolve("--panel") || "#13161c");
  copy.insertBefore(bg, copy.firstChild);

  // The browser's own serializer escapes text and attribute values and writes the xmlns first.
  return new XMLSerializer().serializeToString(copy);
}
