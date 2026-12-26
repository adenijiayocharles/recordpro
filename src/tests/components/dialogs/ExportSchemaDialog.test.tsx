// @vitest-environment jsdom
import { act, cleanup, render, screen, waitFor } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

const mocks = vi.hoisted(() => ({ schemaExportInfo: vi.fn(), schemaPreview: vi.fn(), schemaExport: vi.fn(), cancelExport: vi.fn(), save: vi.fn() }));
vi.mock("@/lib/api", async () => {
  const actual = await vi.importActual<typeof import("@/lib/api")>("@/lib/api");
  return { ...actual, api: mocks };
});
vi.mock("@tauri-apps/plugin-dialog", () => ({ save: mocks.save }));
import { ExportSchemaDialog } from "@/components/dialogs/ExportSchemaDialog";
import type { Conn } from "@/lib/types";

const conn = { id: "c1", config: { driver: "postgres", name: "shop" } } as unknown as Conn;
const info = {
  kinds: [
    { kind: "tables", count: 2 },
    { kind: "views", count: 1 },
    { kind: "grants", count: 1 },
  ],
  needs: [["views", "tables"]],
  not_included: ["aggregate total"],
};
beforeEach(() => {
  mocks.schemaExportInfo.mockReset().mockResolvedValue(info);
  mocks.schemaPreview.mockReset().mockResolvedValue("CREATE TABLE a ();\n");
  mocks.schemaExport.mockReset().mockResolvedValue({ path: "/tmp/public.sql", bytes: 2048, exporter: "built in" });
  mocks.cancelExport.mockReset().mockResolvedValue(undefined);
  mocks.save.mockReset().mockResolvedValue("/tmp/public.sql");
});
afterEach(cleanup);
const open = async () => {
  render(<ExportSchemaDialog conn={conn} schema="public" onClose={() => undefined} />);
  await screen.findByRole("checkbox", { name: "Tables" });
};
const saveButton = () => screen.getByRole("button", { name: "Save as .sql" }) as HTMLButtonElement;
const box = (name: string) => screen.getByRole("checkbox", { name }) as HTMLInputElement;

describe("ExportSchemaDialog", () => {
  it("offers only the kinds the schema has, and names what is left out", async () => {
    await open();
    expect(screen.getAllByRole("checkbox").map((c) => c.closest("label")?.textContent)).toEqual(["Tables", "Views", "Grants and owners"]);
    expect(box("Grants and owners").checked).toBe(false);
    expect(screen.getByText("aggregate total")).toBeTruthy();
  });
  it("saves the chosen contents and kinds to the file picked", async () => {
    await open();
    await userEvent.click(box("Views"));
    await userEvent.click(saveButton());
    expect(mocks.schemaExport).toHaveBeenCalledWith("c1", expect.any(String), { schema: "public", contents: "structure_and_data", kinds: ["tables"], engine: "built_in" }, "/tmp/public.sql", true, expect.any(Function));
    expect((await screen.findByRole("status")).textContent).toContain("Saved to /tmp/public.sql");
  });
  it("previews the script only for structure", async () => {
    await open();
    expect(mocks.schemaPreview).not.toHaveBeenCalled();
    await userEvent.click(screen.getByRole("radio", { name: "Structure only" }));
    expect(await screen.findByDisplayValue(/CREATE TABLE a/)).toBeTruthy();
  });
  it("warns when a ticked kind uses an unticked one, and needs something ticked", async () => {
    await open();
    await userEvent.click(box("Tables"));
    expect(screen.getByText("Views use tables, which are not ticked.")).toBeTruthy();
    await userEvent.click(box("Views"));
    expect(saveButton().disabled).toBe(true);
  });
  it("shows progress and can be cancelled", async () => {
    let fail: (e: unknown) => void = () => {};
    mocks.schemaExport.mockImplementation((_id, _job, _request, _path, _overwrite, onProgress) => {
      onProgress({ bytes: 2048, object: "orders" });
      return new Promise((_, reject) => (fail = reject));
    });
    await open();
    await userEvent.click(saveButton());
    expect(await screen.findByText("Writing orders · 2 KB")).toBeTruthy();
    await userEvent.click(screen.getByRole("button", { name: "Cancel export" }));
    expect(mocks.cancelExport).toHaveBeenCalledWith(mocks.schemaExport.mock.calls[0][1]);
    await act(async () => fail("Export cancelled"));
    await waitFor(() => expect(screen.getByRole("alert").textContent).toContain("Export cancelled"));
  });
  it("shows why the schema could not be read, with nothing to save", async () => {
    mocks.schemaExportInfo.mockRejectedValue("permission denied");
    render(<ExportSchemaDialog conn={conn} schema="public" onClose={() => undefined} />);
    expect((await screen.findByRole("alert")).textContent).toContain("permission denied");
    expect(saveButton().disabled).toBe(true);
  });
  const ready = { ...info, tool: { state: "ready", label: "pg_dump 18" }, tool_not_included: ["another schema's table"] };
  it("says which tool it will use, and uses it", async () => {
    mocks.schemaExportInfo.mockResolvedValue(ready);
    await open();
    expect(screen.getByText("another schema's table")).toBeTruthy();
    expect(screen.queryByText("aggregate total")).toBeNull();
    await userEvent.click(saveButton());
    expect(mocks.schemaExport.mock.calls[0][2].engine).toBe("tool");
  });
  it("says why it uses the built-in exporter instead", async () => {
    mocks.schemaExportInfo.mockResolvedValue({ ...info, tool: { state: "unavailable", reason: "pg_dump was not found" }, tool_not_included: [] });
    await open();
    expect(screen.getByText("Using the built-in exporter: pg_dump was not found.")).toBeTruthy();
    await userEvent.click(saveButton());
    expect(mocks.schemaExport.mock.calls[0][2].engine).toBe("built_in");
  });
  it("offers the built-in exporter when the tool fails, and waits to be asked", async () => {
    mocks.schemaExportInfo.mockResolvedValue(ready);
    mocks.schemaExport.mockRejectedValueOnce("pg_dump failed: no such host");
    await open();
    await userEvent.click(saveButton());
    expect((await screen.findByRole("alert")).textContent).toContain("no such host");
    expect(mocks.schemaExport).toHaveBeenCalledTimes(1);
    await userEvent.click(screen.getByRole("button", { name: "Use the built-in exporter" }));
    expect(mocks.schemaExport).toHaveBeenCalledTimes(2);
    expect(mocks.schemaExport.mock.calls[1][2].engine).toBe("built_in");
    expect(mocks.save).toHaveBeenCalledTimes(1);
  });
  it("does not use mysqldump when grants are asked for", async () => {
    mocks.schemaExportInfo.mockResolvedValue({ ...info, tool: { state: "ready", label: "mysqldump 8" }, tool_not_included: [] });
    render(<ExportSchemaDialog conn={{ id: "c1", config: { driver: "mysql", name: "shop" } } as unknown as Conn} schema="shop" onClose={() => undefined} />);
    await userEvent.click(await screen.findByRole("checkbox", { name: "Grants and owners" }));
    expect(screen.getByText("Using the built-in exporter: mysqldump does not write grants.")).toBeTruthy();
  });
  it("lets the built-in exporter be chosen instead of a ready tool", async () => {
    mocks.schemaExportInfo.mockResolvedValue(ready);
    await open();
    expect((screen.getByRole("radio", { name: "pg_dump 18" }) as HTMLInputElement).checked).toBe(true);
    await userEvent.click(screen.getByRole("radio", { name: "Built-in exporter" }));
    expect(screen.getByText("aggregate total")).toBeTruthy();
    await userEvent.click(saveButton());
    expect(mocks.schemaExport.mock.calls[0][2].engine).toBe("built_in");
  });
  it("says the preview is the built-in exporter's when a tool will write the file", async () => {
    mocks.schemaExportInfo.mockResolvedValue(ready);
    await open();
    await userEvent.click(screen.getByRole("radio", { name: "Structure only" }));
    expect(await screen.findByLabelText("Script (preview from the built-in exporter)")).toBeTruthy();
    await userEvent.click(screen.getByRole("radio", { name: "Built-in exporter" }));
    expect(screen.getByLabelText("Script")).toBeTruthy();
  });
  it("waits for the ticks to settle before reading the schema again for the preview", async () => {
    await open();
    await userEvent.click(screen.getByRole("radio", { name: "Structure only" }));
    await screen.findByDisplayValue(/CREATE TABLE a/);
    mocks.schemaPreview.mockClear();
    await userEvent.click(box("Views"));
    await userEvent.click(box("Views"));
    await userEvent.click(box("Views"));
    await waitFor(() => expect(mocks.schemaPreview).toHaveBeenCalled());
    await new Promise((r) => setTimeout(r, 450));
    expect(mocks.schemaPreview).toHaveBeenCalledTimes(1);
  });
});
