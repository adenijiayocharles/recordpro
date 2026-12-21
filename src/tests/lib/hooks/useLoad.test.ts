// @vitest-environment jsdom
import { act, renderHook, waitFor } from "@testing-library/react";
import { describe, expect, it } from "vitest";
import { useLoad } from "@/lib/hooks/useLoad";

const later = <T,>() => {
  let resolve!: (v: T) => void;
  let reject!: (e: unknown) => void;
  const promise = new Promise<T>((res, rej) => ((resolve = res), (reject = rej)));
  return { promise, resolve, reject };
};

describe("useLoad", () => {
  it("loads, then shows the result", async () => {
    const { result } = renderHook(() => useLoad(() => Promise.resolve("rows"), "a"));
    expect(result.current).toMatchObject({ data: null, loading: true });
    await waitFor(() => expect(result.current).toEqual({ data: "rows", error: null, loading: false }));
  });
  it("reports a failure and keeps the last good result", async () => {
    let fail = false;
    const { result, rerender } = renderHook(({ n }) => useLoad(() => (fail ? Promise.reject(new Error("nope")) : Promise.resolve("old")), String(n)), { initialProps: { n: 0 } });
    await waitFor(() => expect(result.current.data).toBe("old"));
    fail = true;
    rerender({ n: 1 });
    await waitFor(() => expect(result.current).toEqual({ data: "old", error: "nope", loading: false }));
  });
  it("ignores a slow answer for inputs that have since changed", async () => {
    const first = later<string>();
    const second = later<string>();
    const { result, rerender } = renderHook(({ id }) => useLoad(() => (id === 1 ? first.promise : second.promise), String(id)), { initialProps: { id: 1 } });
    rerender({ id: 2 });
    await act(async () => second.resolve("new"));
    await act(async () => first.resolve("stale"));
    expect(result.current.data).toBe("new");
  });
  it("does nothing after unmount", async () => {
    const slow = later<string>();
    const { unmount } = renderHook(() => useLoad(() => slow.promise, "a"));
    unmount();
    await act(async () => slow.resolve("late"));
  });
});
