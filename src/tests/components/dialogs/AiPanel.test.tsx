// @vitest-environment jsdom
import { act, cleanup, fireEvent, render, screen } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

const calls = vi.hoisted(() => ({ aiDecide: vi.fn(() => Promise.resolve()), aiCancel: vi.fn(() => Promise.resolve()), aiStop: vi.fn(() => Promise.resolve()) }));
vi.mock("@/lib/api", async (real) => ({ ...(await real<typeof import("@/lib/api")>()), api: calls }));

import type { AiActivity, AiState, AiWaiting } from "@/lib/api";
import { AiPanel } from "@/components/dialogs/AiPanel";

const waiting = (over: Partial<AiWaiting> = {}): AiWaiting => ({ id: "w1", client: "claude-code", source_id: "s", source: "shop", production: false, sql: "SELECT status,\n  count(*)\nFROM orders", ...over });
const done = (over: Partial<AiActivity> = {}): AiActivity => ({ id: "a1", at_ms: 0, client: "claude-code", source_id: "s", source: "shop", action: "run_query", table: null, sql: "SELECT 1", status: "ok", duration_ms: 12, ...over });
const panel = (state: Partial<AiState>, onOpen = vi.fn()) => {
  render(<AiPanel state={{ stopped: false, waiting: [], activity: [], ...state }} onOpen={onOpen} onClose={() => {}} />);
  return onOpen;
};
/** Let the hold on the approving buttons pass. */
const settle = () => act(() => void vi.advanceTimersByTime(1000));
const button = (name: string) => screen.getByRole("button", { name }) as HTMLButtonElement;
const press = (name: string) => fireEvent.click(screen.getByRole("button", { name }));

beforeEach(() => void vi.useFakeTimers());
afterEach(() => {
  vi.useRealTimers();
  cleanup();
  vi.clearAllMocks();
});

describe("AiPanel", () => {
  it("shows the whole waiting statement and sends each answer", () => {
    panel({ waiting: [waiting()] });
    expect(screen.getByTestId("ai-sql-w1").textContent).toBe("SELECT status,\n  count(*)\nFROM orders");
    settle();
    press("Run once");
    press("Allow until it disconnects");
    press("Refuse");
    expect(calls.aiDecide.mock.calls).toEqual([["w1", "once"], ["w1", "session"], ["w1", "refuse"]]);
  });

  it("does not offer to allow for the session on production", () => {
    panel({ waiting: [waiting({ production: true })] });
    expect(screen.queryByRole("button", { name: "Allow until it disconnects" })).toBeNull();
    expect(screen.getByText("Production")).toBeTruthy();
  });

  it("shows characters that could disguise a statement or a name", () => {
    panel({ waiting: [waiting({ client: "a\u202eb", sql: "SELECT 1 --\r\u200bDROP" })] });
    expect(screen.getByTestId("ai-sql-w1").textContent).toBe("SELECT 1 --\\u{d}\\u{200b}DROP");
    expect(screen.getByText("a\\u{202e}b")).toBeTruthy();
  });

  it("opens a statement without answering it, and stops a running one", () => {
    const onOpen = panel({ activity: [done(), done({ id: "a2", status: "running", sql: "SELECT 2", duration_ms: null }), done({ id: "a3", action: "describe_table", table: "public.orders", sql: null, duration_ms: null })] });
    expect(screen.getByText("described public.orders")).toBeTruthy();
    fireEvent.click(screen.getAllByRole("button", { name: "Open" })[1]);
    expect(onOpen).toHaveBeenCalledWith("s", "SELECT 1");
    press("Stop query");
    expect(calls.aiCancel).toHaveBeenCalledWith("a2");
    expect(calls.aiDecide).not.toHaveBeenCalled();
  });

  it("stops all AI access and turns it back on", () => {
    panel({});
    press("Stop all AI access");
    expect(calls.aiStop).toHaveBeenLastCalledWith(true);
    cleanup();
    panel({ stopped: true });
    press("Turn AI access back on");
    expect(calls.aiStop).toHaveBeenLastCalledWith(false);
  });

  it("shows one request at a time and holds the yes buttons when it changes", () => {
    const state = (list: AiWaiting[]) => <AiPanel state={{ stopped: false, waiting: list, activity: [] }} onOpen={() => {}} onClose={() => {}} />;
    const { rerender } = render(state([waiting(), waiting({ id: "w2", sql: "SELECT 2" })]));
    expect(screen.queryByTestId("ai-sql-w2")).toBeNull();
    expect(screen.getByText("1 more waiting")).toBeTruthy();
    expect(button("Run once").disabled).toBe(true);
    expect(button("Refuse").disabled).toBe(false);
    settle();
    expect(button("Run once").disabled).toBe(false);
    rerender(state([waiting({ id: "w2", sql: "SELECT 2" })]));
    expect(button("Run once").disabled).toBe(true);
    expect(button("Allow until it disconnects").disabled).toBe(true);
  });

  it("does not take a yes until the end of a long statement has been in view", () => {
    const height = vi.spyOn(Element.prototype, "scrollHeight", "get").mockReturnValue(900);
    const shown = vi.spyOn(Element.prototype, "clientHeight", "get").mockReturnValue(200);
    panel({ waiting: [waiting()] });
    settle();
    expect(button("Run once").disabled).toBe(true);
    expect(screen.getByText(/Scroll to the end to allow it/)).toBeTruthy();
    const box = screen.getByTestId("ai-sql-w1");
    Object.defineProperty(box, "scrollTop", { value: 700 }); // jsdom has no layout, so it cannot scroll
    fireEvent.scroll(box);
    expect(button("Run once").disabled).toBe(false);
    height.mockRestore();
    shown.mockRestore();
  });

  it("does not let blank space push part of a statement away", () => {
    panel({ waiting: [waiting({ sql: "SELECT 1\n\n\n\n\n\nUNION" + " ".repeat(300) + "SELECT 2" })] });
    expect(screen.getByTestId("ai-sql-w1").textContent).toBe("SELECT 1\n[5 blank lines]\nUNION [300 spaces] SELECT 2");
    expect(screen.getByText("7 lines")).toBeTruthy();
  });

  it("says when stopping could not be saved", async () => {
    calls.aiStop.mockImplementationOnce(() => Promise.reject({ code: "io", message: "The choice could not be saved" }));
    panel({});
    press("Stop all AI access");
    await act(async () => {});
    expect(screen.getByRole("alert").textContent).toContain("could not be saved");
  });
});
