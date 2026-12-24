// @vitest-environment jsdom
import { cleanup, render, screen, waitFor } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

const mocks = vi.hoisted(() => ({ previewChanges: vi.fn(), applyChanges: vi.fn(), tableDetail: vi.fn() }));
vi.mock("@/lib/api", async () => {
  const actual = await vi.importActual<typeof import("@/lib/api")>("@/lib/api");
  return { ...actual, api: mocks };
});
import { TableActionDialog } from "@/components/dialogs/TableActionDialog";
import type { Conn } from "@/lib/types";

const fk = (from_table: string, on_delete: string) => ({
  name: from_table, from_schema: "main", from_table, from_columns: ["c"], to_schema: "main", to_table: "customers", to_columns: ["id"], on_delete, on_update: "NO ACTION",
});
const ok = { statements: [{ sql: "DROP TABLE customers", ran: true, error: null }], committed: true, rolled_back: false, note: null };
const conn = { id: "c1", config: { driver: "sqlite" } } as unknown as Conn;

beforeEach(() => {
  mocks.previewChanges.mockReset().mockResolvedValue([{ sql: "DROP TABLE customers", label: "DROP TABLE", change: 0, no_transaction: false, destructive: true }]);
  mocks.applyChanges.mockReset().mockResolvedValue(ok);
  mocks.tableDetail.mockReset().mockResolvedValue({ referenced_by: [] });
});
afterEach(cleanup);

const setup = (action: "rename" | "truncate" | "drop", isView = false) => {
  const onDone = vi.fn();
  render(<TableActionDialog conn={conn} schema="main" table="customers" isView={isView} action={action} onClose={() => undefined} onDone={onDone} />);
  return onDone;
};
const button = (name: string) => screen.getByRole("button", { name }) as HTMLButtonElement;
const confirmBox = () => screen.getByLabelText("Type customers to confirm");

describe("TableActionDialog", () => {
  it("drops only after the exact name is typed", async () => {
    const onDone = setup("drop");
    await screen.findByLabelText("SQL preview");
    await userEvent.type(confirmBox(), "Customers");
    expect(button("Drop table").disabled).toBe(true);
    await userEvent.clear(confirmBox());
    await userEvent.type(confirmBox(), "customers");
    await waitFor(() => expect(button("Drop table").disabled).toBe(false));
    await userEvent.click(button("Drop table"));
    expect(mocks.applyChanges).toHaveBeenCalledWith("c1", "main", "customers", [{ kind: "drop_table" }], true, true);
    expect(onDone).toHaveBeenCalledWith({ kind: "drop_table" });
  });

  it("applies once, however often it is clicked", async () => {
    mocks.applyChanges.mockReturnValue(new Promise(() => undefined));
    setup("truncate");
    await userEvent.type(confirmBox(), "customers");
    await waitFor(() => expect(button("Truncate table").disabled).toBe(false));
    await userEvent.dblClick(button("Truncate table"));
    expect(mocks.applyChanges).toHaveBeenCalledTimes(1);
  });

  it("warns when other tables' rows would change", async () => {
    mocks.tableDetail.mockResolvedValue({ referenced_by: [fk("orders", "CASCADE"), fk("notes", "SET NULL"), fk("logs", "RESTRICT"), fk("customers", "CASCADE")] });
    setup("truncate");
    const warning = await screen.findByRole("alert");
    expect(warning.textContent).toContain("orders, notes");
    expect(warning.textContent).not.toContain("logs");
    expect(warning.textContent).not.toContain("customers");
  });

  it("says nothing about cascades where the server refuses instead", async () => {
    mocks.tableDetail.mockResolvedValue({ referenced_by: [fk("orders", "CASCADE")] });
    render(<TableActionDialog conn={{ id: "c2", config: { driver: "postgres" } } as unknown as Conn} schema="main" table="customers" isView={false} action="drop" onClose={() => undefined} onDone={() => undefined} />);
    await userEvent.type(confirmBox(), "customers");
    await waitFor(() => expect(button("Drop table").disabled).toBe(false));
    expect(screen.queryByRole("alert")).toBeNull();
  });

  it("asks for the rename SQL once typing pauses, not per key", async () => {
    setup("rename");
    await userEvent.type(screen.getByLabelText("New name"), "clients");
    await waitFor(() => expect(button("Rename table").disabled).toBe(false));
    expect(mocks.previewChanges).toHaveBeenCalledTimes(1);
  });

  it("stays open and shows the server's refusal", async () => {
    mocks.applyChanges.mockResolvedValue({ ...ok, committed: false, statements: [{ sql: "x", ran: false, error: "FOREIGN KEY constraint failed" }] });
    const onDone = setup("drop");
    await userEvent.type(confirmBox(), "customers");
    await waitFor(() => expect(button("Drop table").disabled).toBe(false));
    await userEvent.click(button("Drop table"));
    expect(await screen.findByText("FOREIGN KEY constraint failed")).toBeTruthy();
    expect(onDone).not.toHaveBeenCalled();
  });

  it("renames to the name typed", async () => {
    const onDone = setup("rename");
    expect(button("Rename table").disabled).toBe(true);
    await userEvent.type(screen.getByLabelText("New name"), "clients");
    await waitFor(() => expect(button("Rename table").disabled).toBe(false));
    await userEvent.click(button("Rename table"));
    expect(onDone).toHaveBeenCalledWith({ kind: "rename_table", to: "clients" });
  });

  it("calls a view a view", () => {
    setup("drop", true);
    expect(screen.getByRole("dialog", { name: "Drop view customers" })).toBeTruthy();
  });

  it("warns about rows further down a chain of cascades", async () => {
    mocks.tableDetail.mockImplementation((_id: string, _schema: string, table: string) =>
      Promise.resolve({
        referenced_by:
          table === "customers"
            ? [fk("orders", "CASCADE"), fk("notes", "SET NULL")]
            : table === "orders"
              ? [fk("items", "CASCADE"), fk("customers", "CASCADE")]
              : table === "items"
                ? [fk("parts", "SET NULL"), fk("orders", "CASCADE")]
                : // Rows that are only blanked are not deleted, so nothing follows from them.
                  [fk("never", "CASCADE")],
      }),
    );
    setup("drop");
    const warning = await screen.findByRole("alert");
    expect(warning.textContent).toContain("orders, notes, items, parts.");
  });

  it("says what a SQLite truncate leaves behind", () => {
    setup("truncate");
    expect(screen.getByRole("dialog").textContent).toContain("delete triggers");
    expect(screen.getByRole("dialog").textContent).toContain("AUTOINCREMENT");
    cleanup();
    render(<TableActionDialog conn={{ id: "c2", config: { driver: "postgres" } } as unknown as Conn} schema="main" table="customers" isView={false} action="truncate" onClose={() => undefined} onDone={() => undefined} />);
    expect(screen.getByRole("dialog").textContent).not.toContain("AUTOINCREMENT");
  });
});
