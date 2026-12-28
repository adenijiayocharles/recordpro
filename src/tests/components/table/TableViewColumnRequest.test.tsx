// @vitest-environment jsdom
import { cleanup, render, screen, waitFor } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { StrictMode } from "react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

const mocks = vi.hoisted(() => ({ tableDetail: vi.fn(), previewChanges: vi.fn(), tablePage: vi.fn(), tableCount: vi.fn(() => Promise.resolve(0)) }));
vi.mock("@/lib/api", async () => {
  const actual = await vi.importActual<typeof import("@/lib/api")>("@/lib/api");
  return { ...actual, api: mocks };
});
import { TableView } from "@/components/table/TableView";
import type { ColumnRequest, Conn } from "@/lib/types";

const column = (name: string) => ({ name, data_type: "text", not_null: false, default: null, generated: null, keys: [], comment: null });
const detail = {
  schema: "main", name: "customers", kind: "table", columns: [column("id"), column("plan")], indexes: [], foreign_keys: [], referenced_by: [], checks: [],
  stats: { rows_estimate: null, total_bytes: null, owner: null, last_analyzed: null, comment: null },
};
const table = { name: "customers", kind: "table" as const, columns: [] };
const source = (readOnly = false) => ({ id: "c1", config: { driver: "sqlite", advanced: { read_only: readOnly } } }) as unknown as Conn;

beforeEach(() => {
  mocks.tableDetail.mockReset().mockResolvedValue(detail);
  mocks.previewChanges.mockReset().mockResolvedValue([]);
});
afterEach(cleanup);

const unsaved = vi.fn();
const view = (request: ColumnRequest | undefined, done: () => void, conn = source()) => (
  <StrictMode>
    <TableView conn={conn} schema="main" table={table} onUnsaved={unsaved} active view="structure" onView={() => undefined} onStatus={() => undefined} onOpenInEditor={() => undefined} onSchemaChanged={() => undefined} externalReload={0} onOpenReference={() => undefined} columnRequest={request} onColumnRequestDone={done} />
  </StrictMode>
);
const queued = () => screen.queryByRole("button", { name: /Review & apply \(\d+\)/ })?.textContent ?? null;

describe("a column action asked for from the Explorer", () => {
  it("queues a drop once, and never twice for the same column", async () => {
    const done = vi.fn();
    const r = render(view({ action: "drop", column: "plan", seq: 1 }, done));
    await waitFor(() => expect(queued()).toContain("(1)"));
    expect(done).toHaveBeenCalledTimes(1);
    r.rerender(view({ action: "drop", column: "plan", seq: 2 }, done));
    await waitFor(() => expect(done).toHaveBeenCalledTimes(2));
    expect(queued()).toContain("(1)");
  });
  it("says it holds unapplied work, and that it no longer does once gone", async () => {
    const r = render(view({ action: "drop", column: "plan", seq: 1 }, vi.fn()));
    await waitFor(() => expect(unsaved).toHaveBeenLastCalledWith(true));
    r.unmount();
    expect(unsaved).toHaveBeenLastCalledWith(false);
  });
  it("opens the rename box", async () => {
    render(view({ action: "rename", column: "plan", seq: 1 }, vi.fn()));
    expect(await screen.findByRole("dialog", { name: "Rename column plan" })).toBeTruthy();
  });
  it("opens Add index with the column ticked", async () => {
    render(view({ action: "index", column: "plan", seq: 1 }, vi.fn()));
    await screen.findByRole("dialog", { name: "Add index to customers" });
    expect((screen.getByRole("checkbox", { name: "plan" }) as HTMLInputElement).checked).toBe(true);
    expect((screen.getByRole("checkbox", { name: "id" }) as HTMLInputElement).checked).toBe(false);
    expect((screen.getByLabelText("Name") as HTMLInputElement).value).toBe("customers_plan_idx");
  });
  it("ticks the new name of a column with a queued rename", async () => {
    const r = render(view({ action: "rename", column: "plan", seq: 1 }, vi.fn()));
    const name = await screen.findByLabelText("New name");
    await userEvent.clear(name);
    await userEvent.type(name, "tier");
    await userEvent.click(screen.getByRole("button", { name: "Add to pending changes" }));
    r.rerender(view({ action: "index", column: "plan", seq: 2 }, vi.fn()));
    await screen.findByRole("dialog", { name: "Add index to customers" });
    expect((screen.getByRole("checkbox", { name: "tier" }) as HTMLInputElement).checked).toBe(true);
  });
  it("does nothing on a read-only source, or for a column that is not there", async () => {
    const done = vi.fn();
    render(view({ action: "drop", column: "plan", seq: 1 }, done, source(true)));
    await waitFor(() => expect(done).toHaveBeenCalled());
    expect(queued()).toBeNull();
    cleanup();
    const gone = vi.fn();
    render(view({ action: "rename", column: "nope", seq: 1 }, gone));
    await waitFor(() => expect(gone).toHaveBeenCalled());
    expect(screen.queryByRole("dialog")).toBeNull();
  });
});
