// @vitest-environment jsdom
import { act, cleanup, fireEvent, render, screen } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

const api = vi.hoisted(() => ({ tablePage: vi.fn(), exportPreview: vi.fn(), exportTable: vi.fn(), exportRows: vi.fn() }));
vi.mock("@/lib/api", async (original) => ({ ...(await original<typeof import("@/lib/api")>()), api }));
vi.mock("@tauri-apps/plugin-dialog", () => ({ save: vi.fn() }));
import { ExportDialog } from "@/components/dialogs/ExportDialog";

const conn = { id: "c", config: { driver: "postgres" } } as never;
const source = { kind: "table" as const, schema: "public", table: "users", columns: ["id"] };
const show = async () => {
  render(<ExportDialog conn={conn} source={source} onClose={() => {}} />);
  await act(async () => {});
};
const click = (el: Element) => act(async () => void fireEvent.click(el));
const exportButton = () => screen.getByRole("button", { name: "Export 2 rows" }) as HTMLButtonElement;

beforeEach(() => {
  api.tablePage.mockResolvedValue({ rows: [[1], [2]], total: 2 });
  api.exportPreview.mockResolvedValue("id\n1\n2\n");
  api.exportTable.mockResolvedValue({ path: "/tmp/users.csv", rows: 2, bytes: 7, text: null });
});
afterEach(() => {
  cleanup();
  vi.clearAllMocks();
});

describe("exporting a table", () => {
  it("writes the file the path box shows, without replacing one", async () => {
    await show();
    await click(exportButton());
    expect(api.exportTable).toHaveBeenCalledWith("c", "public", "users", expect.objectContaining({ format: "csv" }), { kind: "file", path: "~/Downloads/users.csv", overwrite: false });
  });

  it("replaces an existing file only once that is ticked", async () => {
    api.exportTable.mockRejectedValueOnce({ code: "invalid", message: "That file already exists" });
    await show();
    await click(exportButton());
    expect(exportButton().disabled).toBe(true);
    await click(screen.getByRole("checkbox", { name: "Replace the existing file" }));
    await click(exportButton());
    expect(api.exportTable.mock.calls[1][4]).toMatchObject({ overwrite: true });
  });

  it("follows the chosen format in the file name and the options", async () => {
    await show();
    await click(screen.getByRole("option", { name: /JSON/ }));
    expect((screen.getByLabelText("File path") as HTMLInputElement).value).toBe("~/Downloads/users.json");
    await click(exportButton());
    expect(api.exportTable.mock.calls[0][3]).toMatchObject({ format: "json" });
  });
});
