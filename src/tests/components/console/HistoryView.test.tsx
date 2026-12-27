// @vitest-environment jsdom
import { cleanup, render, screen } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";

vi.mock("@/lib/api", async (original) => ({ ...(await original<typeof import("@/lib/api")>()), api: { historyList: vi.fn(() => Promise.resolve([])), historySetAside: vi.fn(() => Promise.resolve("history.sqlite.damaged-1")) } }));
import { HistoryView } from "@/components/console/HistoryView";
import { getSettings, saveSettings } from "@/lib/app/settings";

window.matchMedia = () => ({ matches: false, addEventListener() {} }) as unknown as MediaQueryList;
afterEach(cleanup);

describe("history", () => {
  it.each([
    [365, "1 year"],
    [90, "90 days"],
    [7, "7 days"],
  ])("says it is kept as long as the setting says (%i)", (days, said) => {
    saveSettings({ ...getSettings(), historyDays: days as 7 | 30 | 90 | 365 });
    render(<HistoryView conns={[]} saved={[]} active onOpen={() => {}} />);
    expect(screen.getByText(new RegExp(`history is kept for ${said}`))).toBeTruthy();
  });

  it("says where a damaged history file was put", async () => {
    render(<HistoryView conns={[]} saved={[]} active onOpen={() => {}} />);
    expect(await screen.findByText(/history\.sqlite\.damaged-1/)).toBeTruthy();
  });

  it("lets a damaged copy be cleared when there is nothing else", async () => {
    render(<HistoryView conns={[]} saved={[]} active onOpen={() => {}} />);
    await screen.findByText(/history\.sqlite\.damaged-1/);
    expect((screen.getByRole("button", { name: "Clear history" }) as HTMLButtonElement).disabled).toBe(false);
  });
});
