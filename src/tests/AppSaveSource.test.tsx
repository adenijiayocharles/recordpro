// @vitest-environment jsdom
import { cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import App from "@/App";
import { blankConfig } from "@/lib/api";
import type { ConnectionConfig } from "@/lib/api";
import { fakeLayout } from "./helpers/layout";

fakeLayout();

const invoke = vi.hoisted(() => vi.fn());
vi.mock("@tauri-apps/api/core", () => ({ invoke }));
vi.mock("@tauri-apps/api/event", () => ({ listen: vi.fn(() => Promise.resolve(() => {})) }));
vi.mock("@tauri-apps/api/window", () => ({ getCurrentWindow: () => ({ onCloseRequested: () => Promise.resolve(() => {}) }) }));

const source: ConnectionConfig = { ...blankConfig("mysql"), id: "s1", name: "shop db" };
const commands = () => invoke.mock.calls.map((c) => c[0] as string);

beforeEach(() => {
  invoke.mockReset();
  invoke.mockImplementation((command: string, args?: { config?: ConnectionConfig }) => {
    if (command === "list_connections") return Promise.resolve([source]);
    if (command === "ai_state") return Promise.resolve({ stopped: false, waiting: [], activity: [] });
    if (command === "save_connection") return Promise.resolve(args!.config);
    if (command === "secret_status") return Promise.resolve({ password: true, ssh_secret: false });
    if (command === "connect") return Promise.resolve({ id: "s1", schema: { version: "8", database: "", schemas: [] } });
    return Promise.resolve([]);
  });
});
afterEach(cleanup);

const press = async (name: string) => userEvent.click(await screen.findByRole("button", { name }));
const dialog = () => screen.findByRole("dialog", { name: /data source/i });
const save = async () => userEvent.click(screen.getByRole("button", { name: "Save" }));

describe("saving an edited data source without connecting", () => {
  it("saves and leaves a closed source closed", async () => {
    render(<App />);
    await press("Edit shop db");
    await dialog();
    await save();
    await waitFor(() => expect(screen.queryByRole("dialog", { name: /data source/i })).toBeNull());
    expect(commands()).toContain("save_connection");
    expect(commands()).not.toContain("connect");
    expect(screen.queryByRole("status")?.textContent ?? "").not.toContain("disconnect");
  });

  it("keeps an open source open, and says the changes wait for a reconnect", async () => {
    render(<App />);
    // From the Welcome screen, then edit it from its row in the Explorer.
    await press("Open shop db");
    fireEvent.contextMenu(await screen.findByRole("treeitem", { name: /shop db/ }));
    await userEvent.click(screen.getByRole("menuitem", { name: /^(Edit|Properties)/ }));
    await dialog();
    invoke.mockClear();
    await userEvent.click(screen.getByRole("tab", { name: "Advanced" }));
    await userEvent.click(screen.getByRole("checkbox", { name: /read-only/i }));
    await save();
    await waitFor(() => expect(commands()).toContain("save_connection"));
    expect(commands()).not.toContain("connect");
    expect(commands()).not.toContain("disconnect");
    const said = await screen.findByText(/was saved/);
    expect(said.textContent).toContain("disconnect and connect again");
    expect(said.textContent).toContain("not read-only until then");
  });
});
