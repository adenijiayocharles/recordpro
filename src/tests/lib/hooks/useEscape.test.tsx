// @vitest-environment jsdom
import { cleanup, fireEvent, render } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import { useEscape } from "@/lib/hooks/useEscape";

afterEach(cleanup);

function Probe({ fn, enabled = true }: { fn: () => void; enabled?: boolean }) {
  useEscape(fn, enabled);
  return null;
}

describe("useEscape", () => {
  it("calls the latest handler on Escape and ignores other keys", () => {
    const first = vi.fn();
    const second = vi.fn();
    const { rerender } = render(<Probe fn={first} />);
    rerender(<Probe fn={second} />);
    fireEvent.keyDown(window, { key: "Enter" });
    fireEvent.keyDown(window, { key: "Escape" });
    expect(first).not.toHaveBeenCalled();
    expect(second).toHaveBeenCalledTimes(1);
  });
  it("does nothing while disabled, and stops listening after unmount", () => {
    const fn = vi.fn();
    const { rerender, unmount } = render(<Probe fn={fn} enabled={false} />);
    fireEvent.keyDown(window, { key: "Escape" });
    expect(fn).not.toHaveBeenCalled();
    rerender(<Probe fn={fn} enabled />);
    fireEvent.keyDown(window, { key: "Escape" });
    expect(fn).toHaveBeenCalledTimes(1);
    unmount();
    fireEvent.keyDown(window, { key: "Escape" });
    expect(fn).toHaveBeenCalledTimes(1);
  });
  it("leaves the key alone when something inside already handled it", () => {
    const fn = vi.fn();
    render(<Probe fn={fn} />);
    const e = new KeyboardEvent("keydown", { key: "Escape", cancelable: true });
    e.preventDefault();
    window.dispatchEvent(e);
    expect(fn).not.toHaveBeenCalled();
  });
});
