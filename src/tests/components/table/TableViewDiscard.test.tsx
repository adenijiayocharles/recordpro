// @vitest-environment jsdom
import { cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";

const detail = vi.hoisted(() => ({
  schema: "main", name: "t", kind: "table", columns: [{ name: "id", data_type: "int", not_null: true, default: null, generated: null, keys: ["PK"], comment: null }],
  indexes: [], foreign_keys: [], referenced_by: [], checks: [], stats: { rows_estimate: null, total_bytes: null, owner: null, last_analyzed: null, comment: null },
}));
vi.mock("@/lib/api", async (original) => ({
  ...(await original<typeof import("@/lib/api")>()),
  api: { tableDetail: vi.fn(() => Promise.resolve(detail)), previewChanges: vi.fn(() => Promise.resolve([])), tablePage: vi.fn(() => Promise.resolve({ rows: [], total: 0 })), tableCount: vi.fn(() => Promise.resolve(0)), cancelPage: vi.fn(() => Promise.resolve()) },
}));
import { TableView } from "@/components/table/TableView";

vi.stubGlobal("ResizeObserver", class { observe() {} unobserve() {} disconnect() {} });
Element.prototype.scrollTo = () => {};
afterEach(cleanup);

const conn = { id: "c", config: { driver: "sqlite", advanced: { read_only: false } }, schema: { schemas: [] } } as never;
const table = { name: "t", kind: "table" as const, columns: [{ name: "id", data_type: "int", primary_key: true, foreign_key: false }] };
const view = (mode: "data" | "structure", request?: { action: "drop"; column: string; seq: number }) =>
  render(<TableView conn={conn} schema="main" table={table as never} active view={mode} columnRequest={request} onColumnRequestDone={() => {}} onView={() => {}} onStatus={() => {}} onOpenInEditor={() => {}} onSchemaChanged={() => {}} externalReload={0} onOpenReference={() => {}} />);

describe("throwing away pending changes", () => {
  it("asks before undoing row changes", async () => {
    view("data");
    const add = screen.getByRole("button", { name: "Add row" });
    await waitFor(() => expect(add.hasAttribute("disabled")).toBe(false));
    fireEvent.click(add);
    const undo = screen.getByRole("button", { name: "Undo all changes" });
    fireEvent.click(undo);
    expect(undo.hasAttribute("disabled")).toBe(false);
    fireEvent.click(screen.getByRole("button", { name: "Discard changes" }));
    expect(undo.hasAttribute("disabled")).toBe(true);
  });

  it("asks before discarding structure changes", async () => {
    view("structure", { action: "drop", column: "id", seq: 1 });
    fireEvent.click(await screen.findByRole("button", { name: "Discard pending changes" }));
    expect(screen.getByRole("button", { name: "Discard pending changes" })).toBeTruthy();
    fireEvent.click(screen.getByRole("button", { name: "Discard changes" }));
    expect(screen.queryByRole("button", { name: "Discard pending changes" })).toBeNull();
  });
});
