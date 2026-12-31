// @vitest-environment jsdom
import { cleanup, render, screen } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, describe, expect, it, vi } from "vitest";
import App from "@/App";

const install = vi.hoisted(() => vi.fn());
vi.mock("@/lib/app/updater", () => {
  const state = { phase: "available", version: "9.9.9", notes: null };
  return {
    useUpdate: () => state,
    appVersion: () => Promise.resolve("1.0.0"),
    updater: { install, checkNow: vi.fn(), schedule: () => () => {} },
    FIRST_CHECK_MS: 0,
    CHECK_EVERY_MS: 0,
  };
});
vi.mock("@tauri-apps/api/core", () => ({ invoke: vi.fn((command: string) => Promise.resolve(command === "ai_state" ? { stopped: false, waiting: [], activity: [] } : [])) }));
vi.mock("@tauri-apps/api/event", () => ({ listen: vi.fn(() => Promise.resolve(() => {})) }));
vi.mock("@tauri-apps/api/window", () => ({ getCurrentWindow: () => ({ onCloseRequested: () => Promise.resolve(() => {}) }) }));

afterEach(cleanup);

describe("installing an update from the Welcome screen", () => {
  it("asks first, then installs", async () => {
    render(<App />);
    await userEvent.click(screen.getByRole("button", { name: /settings/i }));
    await userEvent.click(screen.getByRole("button", { name: /updates/i }));
    await userEvent.click(screen.getByRole("button", { name: "Install and restart" }));
    const ask = screen.getByRole("alertdialog", { name: "Install RecordPro 9.9.9?" });
    await userEvent.click([...ask.querySelectorAll("button")].find((b) => b.textContent === "Install and restart")!);
    expect(install).toHaveBeenCalledTimes(1);
  });
});
