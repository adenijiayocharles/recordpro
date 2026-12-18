// @vitest-environment jsdom
import { act, renderHook } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { copyText } from "@/lib/app/clipboard";
import { useFlash } from "@/lib/hooks/useFlash";

// Only the timeout is faked, so React's own scheduling keeps running.
beforeEach(() => vi.useFakeTimers({ toFake: ["setTimeout", "clearTimeout"] }));
afterEach(() => vi.useRealTimers());

describe("useFlash", () => {
  it("shows a value for a moment, and restarts the time when shown again", async () => {
    const { result } = renderHook(() => useFlash<string>(1000));
    expect(result.current[0]).toBeNull();
    await act(async () => result.current[1]("Copied"));
    expect(result.current[0]).toBe("Copied");
    await act(async () => vi.advanceTimersByTime(800));
    await act(async () => result.current[1]("Failed"));
    await act(async () => vi.advanceTimersByTime(800));
    expect(result.current[0]).toBe("Failed");
    await act(async () => vi.advanceTimersByTime(300));
    expect(result.current[0]).toBeNull();
  });
  it("leaves no timer running after it goes away", async () => {
    const { result, unmount } = renderHook(() => useFlash<string>(1000));
    await act(async () => result.current[1]("Copied"));
    unmount();
    expect(vi.getTimerCount()).toBe(0);
  });
});

describe("copyText", () => {
  it("says false instead of throwing when the clipboard is missing or refuses", async () => {
    vi.stubGlobal("navigator", { clipboard: undefined });
    expect(await copyText("x")).toBe(false);
    vi.stubGlobal("navigator", { clipboard: { writeText: () => Promise.reject(new Error("denied")) } });
    expect(await copyText("x")).toBe(false);
    const writeText = vi.fn(() => Promise.resolve());
    vi.stubGlobal("navigator", { clipboard: { writeText } });
    expect(await copyText("hello")).toBe(true);
    expect(writeText).toHaveBeenCalledWith("hello");
    vi.unstubAllGlobals();
  });
});
