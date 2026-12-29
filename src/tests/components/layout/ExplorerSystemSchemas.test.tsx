// @vitest-environment jsdom
import { cleanup, fireEvent, render, screen } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, describe, expect, it } from "vitest";
import { Explorer } from "@/components/layout/Explorer";
import { buildIndex } from "@/lib/app/search";
import type { Conn } from "@/lib/types";
import { fakeLayout } from "../../helpers/layout";

fakeLayout();
afterEach(cleanup);

const table = (name: string) => ({ name, kind: "table" as const, columns: [{ name: "id", data_type: "int", primary_key: true, foreign_key: false }] });
const conn = (driver: string) =>
  ({
    id: driver,
    sample: false,
    version: "1",
    config: { id: driver, name: `${driver} source`, driver, database: "", host: "h", port: 1, user: "u", advanced: { read_only: false } },
    schema: { version: "1", database: "", schemas: [{ name: "shop", tables: [table("orders")] }, { name: "mysql", tables: [table("user")] }] },
  }) as unknown as Conn;
const show = (c: Conn) => render(<Explorer {...({} as Parameters<typeof Explorer>[0])} saved={[c.config]} conns={[c]} activeTable={null} connecting={new Set()} />);
const off = (name: string) => screen.getByRole("menuitem", { name: new RegExp(`^${name}`) }).getAttribute("aria-disabled") === "true";
const openSchema = (name: string) => userEvent.click(screen.getByRole("treeitem", { name: new RegExp(`^${name}`) }));

describe("MySQL's own databases in the Explorer", () => {
  it("are listed closed, while the only database of your own is open", async () => {
    show(conn("mysql"));
    expect(screen.queryByText("orders")).not.toBeNull();
    expect(screen.queryByText("user")).toBeNull();
    await openSchema("mysql1");
    expect(screen.queryByText("user")).not.toBeNull();
  });

  it("cannot be dropped, added to or exported", () => {
    show(conn("mysql"));
    fireEvent.contextMenu(screen.getByRole("treeitem", { name: /^mysql1/ }));
    for (const label of ["New table", "New view", "Drop database"]) expect(off(label)).toBe(true);
  });

  it("have tables that cannot be renamed, emptied, dropped or imported into", async () => {
    show(conn("mysql"));
    await openSchema("mysql1");
    fireEvent.contextMenu(screen.getByText("user"));
    for (const label of ["Rename", "Truncate", "Drop", "Import data"]) expect(off(label)).toBe(true);
    expect(off("Open data")).toBe(false);
  });

  it("are left out of Search everywhere", () => {
    const found = (d: string) => buildIndex([conn(d)], [], false).map((i) => i.label);
    expect(found("mysql")).toContain("orders");
    expect(found("mysql")).not.toContain("user");
    // A PostgreSQL schema that happens to be called mysql is the user's own.
    expect(found("postgres")).toContain("user");
  });
});
