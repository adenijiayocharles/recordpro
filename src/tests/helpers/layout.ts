import { beforeAll, vi } from "vitest";

/** jsdom lays nothing out, so a virtualised list would draw nothing. Give it a window to fill. */
export function fakeLayout(height = 600) {
  beforeAll(() => {
    vi.stubGlobal("ResizeObserver", class { observe() {} unobserve() {} disconnect() {} });
    Object.defineProperty(HTMLElement.prototype, "clientHeight", { configurable: true, get: () => height });
    Object.defineProperty(HTMLElement.prototype, "clientWidth", { configurable: true, get: () => 260 });
    Element.prototype.scrollTo = function (this: Element, to?: ScrollToOptions | number) {
      if (typeof to === "object") this.scrollTop = to.top ?? 0;
      this.dispatchEvent(new Event("scroll"));
    } as never;
  });
}
