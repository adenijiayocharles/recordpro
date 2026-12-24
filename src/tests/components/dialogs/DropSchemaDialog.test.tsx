// @vitest-environment jsdom
import { cleanup, render, screen, waitFor } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

const mocks = vi.hoisted(() => ({ previewDropSchema: vi.fn(), dropSchema: vi.fn() }));
vi.mock("@/lib/api", async () => {
  const actual = await vi.importActual<typeof import("@/lib/api")>("@/lib/api");
  return { ...actual, api: mocks };
});
import { DropSchemaDialog } from "@/components/dialogs/DropSchemaDialog";
import type { SchemaInfo } from "@/lib/api";
import type { Conn } from "@/lib/types";

const schema = { name: "sales", tables: [{ name: "a", kind: "table" }, { name: "b", kind: "table" }, { name: "v", kind: "view" }] } as unknown as SchemaInfo;
const ok = { statements: [{ sql: "DROP SCHEMA", ran: true, error: null }], committed: true, rolled_back: false, note: null };

beforeEach(() => {
  mocks.previewDropSchema.mockReset().mockImplementation((_id, name, cascade) => Promise.resolve([{ sql: `DROP ${name}${cascade ? " CASCADE" : ""}` }]));
  mocks.dropSchema.mockReset().mockResolvedValue(ok);
});
afterEach(cleanup);

const setup = (driver: string) => {
  const onDone = vi.fn();
  render(<DropSchemaDialog conn={{ id: "c1", config: { driver } } as unknown as Conn} schema={schema} onClose={() => undefined} onDone={onDone} />);
  return onDone;
};
const button = (name: string) => screen.getByRole("button", { name }) as HTMLButtonElement;
const type = (text: string) => userEvent.type(screen.getByLabelText("Type sales to confirm"), text);
const cascade = () => screen.queryByRole("checkbox", { name: "Also drop everything in it" });

describe("DropSchemaDialog", () => {
  it("drops only after the name is typed, without CASCADE unless ticked", async () => {
    const onDone = setup("postgres");
    expect(screen.getByText(/2 tables and 1 view/)).toBeTruthy();
    await screen.findByLabelText("SQL preview");
    expect(button("Drop schema").disabled).toBe(true);
    await type("sales");
    await waitFor(() => expect(button("Drop schema").disabled).toBe(false));
    await userEvent.click(button("Drop schema"));
    expect(mocks.dropSchema).toHaveBeenCalledWith("c1", "sales", false);
    expect(onDone).toHaveBeenCalled();
  });

  it("warns and sends CASCADE when ticked", async () => {
    setup("postgres");
    await userEvent.click(cascade()!);
    expect(screen.getByRole("alert").textContent).toMatch(/other schemas/);
    await type("sales");
    await waitFor(() => expect(button("Drop schema").disabled).toBe(false));
    await userEvent.click(button("Drop schema"));
    expect(mocks.dropSchema).toHaveBeenCalledWith("c1", "sales", true);
  });

  it("says a MySQL database goes with everything in it, and has no tick box", () => {
    setup("mysql");
    expect(cascade()).toBeNull();
    expect(screen.getByRole("alert").textContent).toMatch(/everything in it/);
    expect(button("Drop database")).toBeTruthy();
  });

  it("stays open with the server's reason when the drop fails", async () => {
    mocks.dropSchema.mockResolvedValue({ ...ok, committed: false, statements: [{ sql: "DROP", ran: false, error: "schema is not empty" }] });
    const onDone = setup("postgres");
    await type("sales");
    await waitFor(() => expect(button("Drop schema").disabled).toBe(false));
    await userEvent.click(button("Drop schema"));
    expect(await screen.findByText("schema is not empty")).toBeTruthy();
    expect(onDone).not.toHaveBeenCalled();
  });
});
