// @vitest-environment jsdom
import { cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";

const calls = vi.hoisted(() => ({
  aiCommand: vi.fn(() => Promise.resolve("/Applications/Record Pro.app/Contents/MacOS/recordpro")),
  aiState: vi.fn(() => Promise.resolve({ stopped: false, waiting: [], activity: [] })),
  aiStop: vi.fn(() => Promise.resolve()),
}));
vi.mock("@/lib/api", async (real) => ({ ...(await real<typeof import("@/lib/api")>()), api: calls }));
vi.mock("@tauri-apps/api/event", () => ({ listen: () => Promise.resolve(() => {}) }));

import { AiSettings } from "@/components/dialogs/AiSettings";

const copied = vi.fn(() => Promise.resolve());
Object.assign(navigator, { clipboard: { writeText: copied } });
afterEach(cleanup);

describe("AiSettings", () => {
  it("gives the command and the JSON with this program's path, and the risks", async () => {
    render(<AiSettings />);
    const command = 'claude mcp add recordpro -- "/Applications/Record Pro.app/Contents/MacOS/recordpro" --mcp';
    await waitFor(() => expect(screen.getByText(command)).toBeTruthy());
    fireEvent.click(screen.getByRole("button", { name: "Copy command" }));
    expect(copied).toHaveBeenLastCalledWith(command);
    fireEvent.click(screen.getByRole("button", { name: "Copy JSON" }));
    const json = JSON.parse((copied.mock.calls as unknown as [string][])[copied.mock.calls.length - 1][0]);
    expect(json.mcpServers.recordpro).toEqual({ command: "/Applications/Record Pro.app/Contents/MacOS/recordpro", args: ["--mcp"] });
    expect(screen.getByText(/AI provider/)).toBeTruthy();
    expect(screen.getByText(/can only read/)).toBeTruthy();
    fireEvent.click(screen.getByRole("button", { name: "Stop all AI access" }));
    expect(calls.aiStop).toHaveBeenCalledWith(true);
  });

  it("says why when there is no path to give", async () => {
    calls.aiCommand.mockImplementationOnce(() => Promise.reject({ code: "invalid", message: "Move RecordPro to Applications first" }));
    render(<AiSettings />);
    await waitFor(() => expect(screen.getByText("Move RecordPro to Applications first")).toBeTruthy());
    expect(screen.queryByText(/claude mcp add/)).toBeNull();
  });
});
