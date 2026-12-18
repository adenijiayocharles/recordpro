// @vitest-environment jsdom
import { cleanup, fireEvent, render } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import { useShortcuts } from "@/lib/hooks/useShortcuts";

afterEach(() => {
  cleanup();
  vi.useRealTimers();
});

function Probe(props: { search: () => void; settings: () => void; history: () => void }) {
  useShortcuts(props);
  return null;
}
const fns = () => ({ search: vi.fn(), settings: vi.fn(), history: vi.fn() });

describe("useShortcuts", () => {
  it("opens search on a quick double Shift, not on a slow one or one spoiled by another key", () => {
    vi.useFakeTimers({ toFake: ["Date"] });
    const f = fns();
    render(<Probe {...f} />);
    fireEvent.keyDown(window, { key: "Shift" });
    fireEvent.keyDown(window, { key: "Shift" });
    expect(f.search).toHaveBeenCalledTimes(1);
    vi.advanceTimersByTime(1000);
    fireEvent.keyDown(window, { key: "Shift" });
    vi.advanceTimersByTime(1000);
    fireEvent.keyDown(window, { key: "Shift" });
    fireEvent.keyDown(window, { key: "Shift" });
    fireEvent.keyDown(window, { key: "a" });
    fireEvent.keyDown(window, { key: "Shift" });
    expect(f.search).toHaveBeenCalledTimes(2);
  });
  it("runs the action bound to a key, using the latest handlers", () => {
    const first = fns();
    const second = fns();
    const { rerender } = render(<Probe {...first} />);
    rerender(<Probe {...second} />);
    // Mod is Cmd on a Mac and Ctrl elsewhere; jsdom is not a Mac.
    fireEvent.keyDown(window, { key: "k", ctrlKey: true });
    expect(first.search).not.toHaveBeenCalled();
    expect(second.search).toHaveBeenCalledTimes(1);
  });
});
