// @vitest-environment jsdom
import { act, renderHook } from "@testing-library/react";
import { beforeEach, describe, expect, it, vi } from "vitest";
import type { Conn } from "@/lib/types";

const endSession = vi.fn(() => Promise.resolve());
vi.mock("@/lib/api", () => ({ api: { endSession: (...a: unknown[]) => (endSession as (...x: unknown[]) => Promise<void>)(...a) } }));
import { useTabs } from "@/lib/hooks/useTabs";

const conn = { id: "c1" } as Conn;
beforeEach(() => endSession.mockClear());

describe("useTabs", () => {
  it("opens a table once, switching its view instead of duplicating it", () => {
    const { result } = renderHook(() => useTabs(() => undefined));
    act(() => result.current.openTable(conn, "main", "users"));
    act(() => result.current.openTable(conn, "main", "users", "structure"));
    expect(result.current.tabs).toHaveLength(1);
    expect(result.current.tabs[0]).toMatchObject({ kind: "table", view: "structure" });
    expect(result.current.activeKey).toBe("c1/main/users");
  });
  it("numbers consoles and ends the session of one that closes", () => {
    const changed = vi.fn();
    const { result } = renderHook(() => useTabs(changed));
    act(() => result.current.openConsole(conn, "", false));
    act(() => result.current.openConsole(conn, "select 1", true));
    expect(result.current.tabs.map((t) => t.title)).toEqual(["console", "console 2"]);
    act(() => result.current.closeTabs(["console:2"]));
    expect(endSession).toHaveBeenCalledWith("c1", "console:2");
    expect(result.current.activeKey).toBe("console:1");
    expect(changed).toHaveBeenCalledTimes(1);
  });
  it("asks before closing a console with an open transaction, and closes it on yes", () => {
    const { result } = renderHook(() => useTabs(() => undefined));
    act(() => result.current.openConsole(conn, "", false));
    act(() => result.current.setTxn("console:1", true));
    act(() => result.current.closeTabs(["console:1"]));
    expect(result.current.tabs).toHaveLength(1);
    expect(result.current.pendingClose).toMatchObject({ txn: true, edits: false });
    act(() => result.current.cancelClose());
    expect(result.current.tabs).toHaveLength(1);
    act(() => result.current.closeTabs(["console:1"]));
    act(() => result.current.confirmClose());
    expect(result.current.tabs).toHaveLength(0);
    expect(result.current.activeKey).toBeNull();
  });
  it("drops a removed source's tabs", () => {
    const { result } = renderHook(() => useTabs(() => undefined));
    act(() => result.current.openTable(conn, "main", "users"));
    act(() => result.current.openHistory());
    act(() => result.current.dropConnTabs("c1"));
    expect(result.current.tabs.map((t) => t.key)).toEqual(["history"]);
  });
  it("does not bring back a tab closed while a table action was running", () => {
    const { result } = renderHook(() => useTabs(() => undefined));
    act(() => result.current.openTable(conn, "main", "other"));
    act(() => result.current.openTable(conn, "main", "orders"));
    // What the dialog holds on to from before the action started.
    const { applyTableAction } = result.current;
    act(() => result.current.closeTabs(["c1/main/other"]));
    act(() => applyTableAction("c1", "main", "orders", { kind: "rename_table", to: "sales" }));
    expect(result.current.tabs.map((t) => t.key)).toEqual(["c1/main/sales"]);
    expect(result.current.activeKey).toBe("c1/main/sales");
  });
  it("opens a table's structure with a column action, asks anew each time, and forgets it once used", () => {
    const { result } = renderHook(() => useTabs(() => undefined));
    act(() => result.current.openColumnAction(conn, "main", "users", "email", "drop"));
    const first = result.current.activeTab;
    expect(first).toMatchObject({ view: "structure", columnRequest: { action: "drop", column: "email" } });
    act(() => result.current.clearColumnRequest("c1/main/users"));
    expect(result.current.activeTab).toMatchObject({ columnRequest: undefined });
    act(() => result.current.openColumnAction(conn, "main", "users", "email", "drop"));
    expect(result.current.tabs).toHaveLength(1);
    const seq = (t: unknown) => (t as { columnRequest: { seq: number } }).columnRequest.seq;
    expect(seq(result.current.activeTab)).toBeGreaterThan(seq(first));
  });
  it("asks before closing a tab with unapplied edits", () => {
    const { result } = renderHook(() => useTabs(() => undefined));
    act(() => result.current.openTable(conn, "main", "users"));
    act(() => result.current.setUnsaved("c1/main/users", true));
    act(() => result.current.closeTabs(["c1/main/users"]));
    expect(result.current.tabs).toHaveLength(1);
    expect(result.current.pendingClose).toMatchObject({ txn: false, edits: true });
    act(() => result.current.confirmClose());
    expect(result.current.tabs).toHaveLength(0);
    expect(result.current.hasUnsaved()).toBe(false);
  });
  it("asks before a source with work to lose is disconnected, and answers either way", async () => {
    const { result } = renderHook(() => useTabs(() => undefined));
    act(() => result.current.openConsole(conn, "", false));
    await expect(result.current.confirmLosing("c1")).resolves.toBe(true);
    act(() => result.current.setTxn("console:1", true));
    let answer!: Promise<boolean>;
    act(() => void (answer = result.current.confirmLosing("c1")));
    act(() => result.current.cancelClose());
    await expect(answer).resolves.toBe(false);
    act(() => void (answer = result.current.confirmLosing("c1")));
    act(() => result.current.confirmClose());
    await expect(answer).resolves.toBe(true);
  });
});

describe("useTabs with a routine running", () => {
  const key = "routine:c1/shop/procedure/p";
  const open = () => {
    const hook = renderHook(() => useTabs(() => undefined));
    act(() => hook.result.current.openRoutine(conn, "shop", "procedure", "p"));
    return hook;
  };

  it("asks before closing its tab, and stops it on yes", async () => {
    const { result } = open();
    const stop = vi.fn(() => Promise.resolve(true));
    act(() => result.current.setRunning(key, stop));
    expect(result.current.hasUnsaved()).toBe(true);
    act(() => result.current.closeTabs([key]));
    expect(result.current.tabs).toHaveLength(1);
    expect(result.current.pendingClose).toMatchObject({ running: true, edits: false });
    expect(stop).not.toHaveBeenCalled();
    await act(async () => result.current.confirmClose());
    expect(stop).toHaveBeenCalledTimes(1);
    expect(result.current.tabs).toHaveLength(0);
  });

  it("closes without asking once it has finished", () => {
    const { result } = open();
    act(() => result.current.setRunning(key, () => Promise.resolve()));
    act(() => result.current.setRunning(key, null));
    act(() => result.current.closeTabs([key]));
    expect(result.current.tabs).toHaveLength(0);
  });

  it("stops it when the routine is dropped", () => {
    const { result } = open();
    const stop = vi.fn(() => Promise.resolve());
    act(() => result.current.setRunning(key, stop));
    act(() => result.current.routineDropped("c1", "shop", "procedure", "p"));
    expect(stop).toHaveBeenCalledTimes(1);
    expect(result.current.tabs).toHaveLength(0);
  });
});
