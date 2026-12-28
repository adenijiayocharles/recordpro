// @vitest-environment jsdom
import { act, cleanup, fireEvent, render, screen } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

const api = vi.hoisted(() => ({ previewChanges: vi.fn(), previewNewTable: vi.fn(), createTable: vi.fn(), listColumnTypes: vi.fn() }));
vi.mock("@/lib/api", async (original) => ({ ...(await original<typeof import("@/lib/api")>()), api }));
import { AddColumnDialog } from "@/components/dialogs/AddColumnDialog";
import { AddIndexDialog } from "@/components/dialogs/AddIndexDialog";
import { NewTableDialog } from "@/components/dialogs/NewTableDialog";

const conn = { id: "c", config: { driver: "postgres", name: "db" }, schema: { schemas: [] } } as never;
const wait = () => act(async () => void (await vi.advanceTimersByTimeAsync(400)));
const type = (label: RegExp | string, value: string) => fireEvent.change(screen.getByLabelText(label), { target: { value } });
const button = (name: string) => screen.getByRole("button", { name }) as HTMLButtonElement;

beforeEach(() => {
  vi.useFakeTimers();
  api.previewChanges.mockResolvedValue([{ change: 0, sql: "ALTER TABLE t" }]);
  api.previewNewTable.mockResolvedValue([{ change: 0, sql: "CREATE TABLE t" }]);
  api.listColumnTypes.mockResolvedValue([]);
});
afterEach(() => {
  cleanup();
  vi.useRealTimers();
  vi.clearAllMocks();
});

describe("adding an index", () => {
  it("queues exactly the columns picked, in the order picked", async () => {
    const add = vi.fn();
    render(<AddIndexDialog conn={conn} schema="public" table="t" existingColumns={["a", "b"]} pending={[]} onCancel={() => {}} onAdd={add} />);
    expect(button("Add to pending changes").disabled).toBe(true);
    fireEvent.click(screen.getByRole("checkbox", { name: "b" }));
    fireEvent.click(screen.getByRole("checkbox", { name: "a" }));
    await wait();
    fireEvent.click(button("Add to pending changes"));
    expect(add).toHaveBeenCalledWith(expect.objectContaining({ kind: "add_index", columns: ["b", "a"], unique: false }));
  });

  it("cannot be added while the backend refuses it, and says why", async () => {
    api.previewChanges.mockRejectedValue({ code: "invalid", message: "Change 1: that name is taken" });
    render(<AddIndexDialog conn={conn} schema="public" table="t" existingColumns={["a"]} pending={[]} onCancel={() => {}} onAdd={() => {}} />);
    fireEvent.click(screen.getByRole("checkbox", { name: "a" }));
    await wait();
    expect(screen.getByRole("alert").textContent).toBe("that name is taken");
    expect(button("Add to pending changes").disabled).toBe(true);
  });
});

describe("adding a column", () => {
  it("queues the column once the backend has written its SQL", async () => {
    const add = vi.fn();
    render(<AddColumnDialog conn={conn} schema="public" table="t" existingColumns={["a"]} pending={[]} onCancel={() => {}} onAdd={add} />);
    type(/^Name/, " note ");
    expect(button("Add to pending changes").disabled).toBe(true);
    fireEvent.change(screen.getByLabelText(/^Type/), { target: { value: "other" } });
    type(/^Type name/, "text");
    await wait();
    fireEvent.click(button("Add to pending changes"));
    expect(add).toHaveBeenCalledWith(expect.objectContaining({ kind: "add_column", name: "note", data_type: "text", not_null: false }));
  });
});

describe("a new table", () => {
  const fill = async (onCreated: (name: string) => void) => {
    render(<NewTableDialog conn={conn} schema="public" onClose={() => {}} onCreated={onCreated} />);
    type(/^Table name/, "orders");
    type("Column 1 name", "id");
    await wait();
  };

  it("sends the structure, not SQL, and reports the table made", async () => {
    api.createTable.mockResolvedValue({ committed: true, statements: [] });
    const created = vi.fn();
    await fill(created);
    await act(async () => void fireEvent.click(button("Create table")));
    expect(api.createTable).toHaveBeenCalledWith("c", "public", expect.objectContaining({ name: "orders", columns: [expect.objectContaining({ name: "id" })] }));
    expect(created).toHaveBeenCalledWith("orders");
  });

  it("stays open with the database's error when it fails", async () => {
    api.createTable.mockResolvedValue({ committed: false, statements: [{ error: "permission denied" }] });
    const created = vi.fn();
    await fill(created);
    await act(async () => void fireEvent.click(button("Create table")));
    expect(screen.getByRole("alert").textContent).toBe("permission denied");
    expect(created).not.toHaveBeenCalled();
  });
});
