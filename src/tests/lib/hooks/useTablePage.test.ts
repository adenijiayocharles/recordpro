// @vitest-environment jsdom
import { act, cleanup, renderHook, waitFor } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";

const mocks = vi.hoisted(() => ({ tablePage: vi.fn(), cancelPage: vi.fn(() => Promise.resolve()) }));
vi.mock("@/lib/api", async (original) => ({ ...(await original<typeof import("@/lib/api")>()), api: mocks }));
import { useTablePage } from "@/lib/hooks/useTablePage";

const args = () => ({
  conn: { id: "c" } as never,
  schema: "main",
  table: { name: "t", columns: [] } as never,
  view: "data" as const,
  externalReload: 0,
  onFilterApplied: () => {},
});
const jobOf = (call: number) => mocks.tablePage.mock.calls[call][8] as string;

afterEach(() => {
  cleanup();
  vi.clearAllMocks();
});

describe("loading a table page", () => {
  it("offers Stop once it is slow, and stops the load that is running", async () => {
    mocks.tablePage.mockReturnValue(new Promise(() => {}));
    const a = args();
    const { result } = renderHook(() => useTablePage(a));
    expect(result.current.slow).toBe(false);
    await waitFor(() => expect(result.current.slow).toBe(true), { timeout: 2000 });
    act(() => result.current.stop());
    expect(mocks.cancelPage).toHaveBeenCalledWith(jobOf(0));
  });

  it("cancels a load that a newer one replaces, and not one that has finished", async () => {
    mocks.tablePage.mockReturnValueOnce(new Promise(() => {})).mockResolvedValue({ rows: [], total: 0 });
    const a = args();
    const { result, unmount } = renderHook(() => useTablePage(a));
    act(() => result.current.reload());
    expect(mocks.cancelPage).toHaveBeenCalledExactlyOnceWith(jobOf(0));
    await waitFor(() => expect(result.current.loading).toBe(false));
    unmount();
    expect(mocks.cancelPage).toHaveBeenCalledTimes(1);
  });
});
