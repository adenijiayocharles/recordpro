// @vitest-environment jsdom
import { cleanup, fireEvent, render, screen } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";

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
const press = (name: string) => fireEvent.click(screen.getByRole("button", { name }));

afterEach(() => {
  cleanup();
  vi.clearAllMocks();
});

describe("AiPanel", () => {
  it("shows the whole waiting statement and sends each answer", () => {
    panel({ waiting: [waiting()] });
    expect(screen.getByTestId("ai-sql-w1").textContent).toBe("SELECT status,\n  count(*)\nFROM orders");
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
});
