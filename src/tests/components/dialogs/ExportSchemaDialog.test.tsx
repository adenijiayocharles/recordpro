// @vitest-environment jsdom
import { cleanup, render, screen } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

const mocks = vi.hoisted(() => ({ schemaDdl: vi.fn(), saveText: vi.fn(), save: vi.fn() }));
vi.mock("@/lib/api", async () => {
  const actual = await vi.importActual<typeof import("@/lib/api")>("@/lib/api");
  return { ...actual, api: mocks };
});
vi.mock("@tauri-apps/plugin-dialog", () => ({ save: mocks.save }));
import { ExportSchemaDialog } from "@/components/dialogs/ExportSchemaDialog";
import type { Conn } from "@/lib/types";

const conn = { id: "c1", config: { driver: "postgres", name: "shop" } } as unknown as Conn;
beforeEach(() => {
  mocks.schemaDdl.mockReset().mockResolvedValue("CREATE TABLE a ();\n");
  mocks.saveText.mockReset().mockResolvedValue("/tmp/public.sql");
  mocks.save.mockReset().mockResolvedValue("/tmp/public.sql");
});
afterEach(cleanup);
const open = () => render(<ExportSchemaDialog conn={conn} schema="public" onClose={() => undefined} />);
const saveButton = () => screen.getByRole("button", { name: "Save as .sql" }) as HTMLButtonElement;

describe("ExportSchemaDialog", () => {
  it("shows the script and saves it where asked", async () => {
    open();
    expect(await screen.findByDisplayValue(/CREATE TABLE a/)).toBeTruthy();
    await userEvent.click(saveButton());
    expect(mocks.saveText).toHaveBeenCalledWith("/tmp/public.sql", "CREATE TABLE a ();\n", true);
    expect(await screen.findByText("Saved to /tmp/public.sql")).toBeTruthy();
  });
  it("saves nothing when the file dialog is cancelled", async () => {
    mocks.save.mockResolvedValue(null);
    open();
    await screen.findByDisplayValue(/CREATE TABLE a/);
    await userEvent.click(saveButton());
    expect(mocks.saveText).not.toHaveBeenCalled();
  });
  it("shows why the script could not be made, with nothing to save", async () => {
    mocks.schemaDdl.mockRejectedValue("permission denied");
    open();
    expect((await screen.findByRole("alert")).textContent).toContain("permission denied");
    expect(saveButton().disabled).toBe(true);
  });
});
