// @vitest-environment jsdom
import { act, cleanup, fireEvent, render, screen } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";

vi.mock("@/lib/app/updater", () => ({ useUpdate: () => ({ status: "idle" }), updater: {}, appVersion: () => Promise.resolve("1.0.0") }));
const settings = vi.hoisted(() => ({ save: vi.fn() }));
vi.mock("@/lib/app/settings", async (original) => ({ ...(await original<typeof import("@/lib/app/settings")>()), saveSettings: settings.save }));
import { SettingsDialog } from "@/components/dialogs/SettingsDialog";
import { DEFAULTS } from "@/lib/app/settings";

const onClose = vi.fn();
const show = async () => {
  render(<SettingsDialog onClose={onClose} onInstall={() => {}} />);
  await act(async () => {});
};
const press = (name: string) => fireEvent.click(screen.getByRole("button", { name }));

afterEach(() => {
  cleanup();
  vi.clearAllMocks();
});

describe("settings", () => {
  it("saves nothing on Cancel", async () => {
    await show();
    press("Reset to defaults");
    press("Cancel");
    expect(settings.save).not.toHaveBeenCalled();
    expect(onClose).toHaveBeenCalled();
  });

  it("saves and stays open on Apply, and closes on OK", async () => {
    await show();
    press("Apply");
    expect(settings.save).toHaveBeenCalledWith(DEFAULTS);
    expect(onClose).not.toHaveBeenCalled();
    press("OK");
    expect(onClose).toHaveBeenCalled();
  });

  it("says what Apply and Reset did, until the next change or a moment later", async () => {
    await show();
    vi.useFakeTimers();
    expect(screen.queryByText("Settings saved.")).toBeNull();
    press("Apply");
    expect(screen.getByText("Settings saved.")).toBeTruthy();
    // A change that is not saved yet must not sit beside "saved".
    fireEvent.click(screen.getByRole("radio", { name: "#9ece6a" }));
    expect(screen.queryByText("Settings saved.")).toBeNull();
    press("Reset to defaults");
    expect(screen.getByText("Defaults filled in. Apply or OK saves them.")).toBeTruthy();
    void act(() => vi.advanceTimersByTime(4000));
    expect(screen.queryByText("Defaults filled in. Apply or OK saves them.")).toBeNull();
    vi.useRealTimers();
  });

  it("opens every section", async () => {
    await show();
    for (const name of ["Appearance", "Editor", "Keymap", "Data views", "Query execution", "Drivers", "Updates"]) {
      const found = screen.queryByRole("button", { name });
      if (!found) continue;
      fireEvent.click(found);
      expect(found.getAttribute("aria-current"), name).toBe("page");
    }
    expect(screen.getAllByRole("button").filter((b) => b.className.includes("set-nav-item")).length).toBeGreaterThanOrEqual(6);
  });
});
