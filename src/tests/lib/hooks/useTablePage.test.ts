// @vitest-environment jsdom
import { act, cleanup, renderHook, waitFor } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

const mocks = vi.hoisted(() => ({ tablePage: vi.fn(), tableCount: vi.fn((..._: unknown[]) => new Promise<number>(() => {})), cancelPage: vi.fn(() => Promise.resolve()) }));
vi.mock("@/lib/api", async (original) => ({ ...(await original<typeof import("@/lib/api")>()), api: mocks }));
import { PAGE_SIZE, useTablePage } from "@/lib/hooks/useTablePage";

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
    expect(mocks.cancelPage).toHaveBeenCalledWith(jobOf(0));
    await waitFor(() => expect(result.current.loading).toBe(false));
    unmount();
    expect(mocks.cancelPage).not.toHaveBeenCalledWith(jobOf(1));
  });
});

const rows = (n: number) => Array.from({ length: n }, (_, i) => [i]);
const settle = () => act(async () => {});
const open = () => {
  const a = args();
  return renderHook(() => useTablePage(a));
};

let count: { resolve: (n: number) => void; reject: (e: unknown) => void };

beforeEach(() => {
  mocks.tablePage.mockResolvedValue({ rows: rows(PAGE_SIZE), total: 0 });
  mocks.tableCount.mockImplementation(() => new Promise((resolve, reject) => (count = { resolve, reject })));
});
describe("rows before the count", () => {
  it("shows its rows while the count is still running", async () => {
    const { result } = open();
    await settle();
    expect(result.current.shown).toBe(PAGE_SIZE);
    expect(result.current.total).toBeNull();
    // A full page may well have another after it.
    expect(result.current.lastPage).toBe(1);
    await act(async () => count.resolve(1200));
    expect(result.current.total).toBe(1200);
    expect(result.current.lastPage).toBe(2);
  });

  it("counts once, not again for each page", async () => {
    const { result } = open();
    await settle();
    await act(async () => count.resolve(1200));
    act(() => result.current.setPageIndex(1));
    await settle();
    expect(mocks.tableCount).toHaveBeenCalledOnce();
    act(() => result.current.reload());
    await settle();
    expect(mocks.tableCount).toHaveBeenCalledTimes(2);
  });

  it("keeps the rows when the count fails", async () => {
    const { result } = open();
    await settle();
    await act(async () => count.reject({ code: "invalid", message: "Stopped" }));
    expect(result.current.shown).toBe(PAGE_SIZE);
    expect(result.current.total).toBeNull();
    expect(result.current.counting).toBe(false);
    expect(result.current.error).toBeNull();
  });

  it("stops a count nobody is waiting for", async () => {
    const view = open();
    await settle();
    const job = mocks.tableCount.mock.calls[0][4];
    view.unmount();
    expect(mocks.cancelPage).toHaveBeenCalledWith(job);
  });

  it("moves to the last page there is when the rows have gone", async () => {
    const { result } = open();
    await settle();
    await act(async () => count.resolve(1200));
    mocks.tablePage.mockImplementation((_c, _s, _t, _sort, offset) => Promise.resolve({ rows: offset >= 500 ? [] : rows(10), total: 0 }));
    act(() => result.current.setPageIndex(2));
    await settle();
    await act(async () => count.resolve(10));
    expect(result.current.pageIndex).toBe(0);
    expect(result.current.total).toBe(10);
  });
});
