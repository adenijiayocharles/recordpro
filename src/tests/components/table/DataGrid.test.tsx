// @vitest-environment jsdom
import { act, cleanup, fireEvent, render, screen } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";

// jsdom has no layout, so every row counts as visible.
vi.mock("@tanstack/react-virtual", () => ({
  useVirtualizer: ({ count }: { count: number }) => ({ getTotalSize: () => count * 29, measure() {}, getVirtualItems: () => Array.from({ length: count }, (_, index) => ({ index, start: index * 29 })) }),
}));
import { DataGrid, type GridEdit } from "@/components/table/DataGrid";

Element.prototype.scrollTo = () => {};
afterEach(cleanup);

const columns = [{ name: "doc", data_type: "json" }] as never;
const edit = { loadedCount: 1, valueAt: (_r: number, _c: string, raw: unknown) => raw, rowState: () => undefined, isChanged: () => false, commit: () => {}, selection: null, onSelect: () => {}, addRow() {}, cloneRows() {}, deleteRows() {}, addRows() {} } as unknown as GridEdit;
const grid = (rows: string[][]) => <DataGrid columns={columns} rows={rows} offset={0} selectedColumn={null} onSelectColumn={() => {}} resetKey="same" edit={edit} />;
const openJson = () => {
  fireEvent.contextMenu(screen.getAllByRole("gridcell")[0]);
  fireEvent.click(screen.getByText("View as JSON"));
};

describe("a cell that is open while the rows change", () => {
  it("is closed when another row has taken its place", async () => {
    const { rerender } = render(grid([['{"row":"A"}']]));
    openJson();
    await act(async () => rerender(grid([['{"row":"B"}']])));
    expect(screen.queryByLabelText("JSON")).toBeNull();
  });

  it("stays open when the same row is loaded again", async () => {
    const { rerender } = render(grid([['{"row":"A"}']]));
    openJson();
    await act(async () => rerender(grid([['{"row":"A"}']])));
    expect(screen.getByLabelText("JSON")).toBeTruthy();
  });
});

describe("the menu from the keyboard", () => {
  it("opens for the active cell on Shift+F10", () => {
    render(grid([['{"row":"A"}']]));
    fireEvent.mouseDown(screen.getAllByRole("gridcell")[0], { button: 0 });
    fireEvent.click(screen.getAllByRole("gridcell")[0]);
    fireEvent.keyDown(screen.getByRole("grid"), { key: "F10", shiftKey: true });
    expect(screen.getByText("View as JSON")).toBeTruthy();
  });
});
