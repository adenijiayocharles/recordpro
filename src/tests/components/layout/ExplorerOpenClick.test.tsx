// @vitest-environment jsdom
import { cleanup, fireEvent, render, screen } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import { Explorer } from "@/components/layout/Explorer";
import { blankConfig } from "@/lib/api";
import { saveSettings, DEFAULTS } from "@/lib/app/settings";
import { fakeLayout } from "../../helpers/layout";

fakeLayout();
afterEach(() => {
  cleanup();
  saveSettings(DEFAULTS);
});

const show = () => {
  const config = { ...blankConfig("sqlite"), id: "c", name: "mine" };
  const conn = {
    id: "c",
    config,
    version: "3",
    schema: { database: "main", schemas: [{ name: "main", tables: [{ name: "orders", kind: "table", columns: [] }] }] },
  };
  const open = vi.fn();
  const props = { saved: [config], conns: [conn], activeTable: null, connecting: new Set(), onOpenTable: open };
  render(<Explorer {...(props as unknown as Parameters<typeof Explorer>[0])} />);
  return { open, row: screen.getByRole("button", { name: "orders" }) };
};

describe("Opening a table from the Explorer", () => {
  it("opens on a single click by default", () => {
    const { open, row } = show();
    fireEvent.click(row, { detail: 1 });
    expect(open).toHaveBeenCalledTimes(1);
  });

  it("waits for a double-click when set to, selecting the row on the first", () => {
    saveSettings({ ...DEFAULTS, openTableOn: "double" });
    const { open, row } = show();
    fireEvent.click(row, { detail: 1 });
    expect(open).not.toHaveBeenCalled();
    expect(document.activeElement).toBe(row);
    fireEvent.click(row, { detail: 2 });
    fireEvent.doubleClick(row, { detail: 2 });
    expect(open).toHaveBeenCalledTimes(1);
  });

  it("still opens from the keyboard", () => {
    saveSettings({ ...DEFAULTS, openTableOn: "double" });
    const { open, row } = show();
    // Enter and Space press a button as a click that counts no mouse presses.
    fireEvent.click(row, { detail: 0 });
    expect(open).toHaveBeenCalledTimes(1);
  });
});
