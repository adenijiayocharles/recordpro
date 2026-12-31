// @vitest-environment jsdom
import { cleanup, fireEvent, render, screen } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { Explorer } from "@/components/layout/Explorer";
import { api } from "@/lib/api";
import type { Conn } from "@/lib/types";
import { fakeLayout } from "../../helpers/layout";

fakeLayout();
afterEach(cleanup);

function conn(driver: string, readOnly = false, schema = "shop"): Conn {
  return {
    id: driver,
    sample: false,
    version: "1",
    config: { id: driver, name: `${driver} source`, driver, database: "shop", host: "localhost", port: 1, user: "u", file: "/tmp/a.db", advanced: { read_only: readOnly } },
    schema: { version: "1", database: "shop", schemas: [{ name: schema, tables: [{ name: "orders", kind: "table", columns: [] }] }] },
  } as unknown as Conn;
}

const view = (c: Conn) => {
  const onOpenRoutine = vi.fn();
  const onDropRoutine = vi.fn();
  const props = { saved: [c.config], conns: [c], activeTable: null, connecting: new Set<string>(), onOpenRoutine, onDropRoutine, onRefresh: vi.fn() } as unknown as Parameters<typeof Explorer>[0];
  render(<Explorer {...props} />);
  return { onOpenRoutine, onDropRoutine };
};

const row = (name: string) => screen.getByRole("treeitem", { name: new RegExp(`^${name}`) });
const open = (name: string) => userEvent.click(row(name));
const item = (name: string) => screen.getByRole("menuitem", { name: new RegExp(`^${name}`) });
const off = (name: string) => item(name).getAttribute("aria-disabled") === "true";

describe("Routines in the Explorer", () => {
  let list: ReturnType<typeof vi.spyOn>;
  beforeEach(() => {
    list = vi.spyOn(api, "listRoutines").mockResolvedValue([
      { name: "add_order", kind: "procedure" },
      { name: "total", kind: "function" },
    ]);
  });
  afterEach(() => list.mockRestore());

  it("is offered for MySQL only", () => {
    for (const d of ["postgres", "sqlite", "mongodb", "redis"]) {
      view(conn(d));
      expect(screen.queryByRole("treeitem", { name: /^procedures/ })).toBeNull();
      cleanup();
    }
    view(conn("mysql"));
    expect(screen.queryByRole("treeitem", { name: /^functions/ })).not.toBeNull();
    expect(screen.queryByRole("treeitem", { name: /^procedures/ })).not.toBeNull();
  });

  it("is read as soon as the source is connected, without opening a folder", async () => {
    view(conn("mysql"));
    await vi.waitFor(() => expect(row("procedures").textContent).toContain("1"));
    expect(row("functions").textContent).toContain("1");
    expect(row("procedures").getAttribute("aria-expanded")).toBe("false");
    expect(row("functions").getAttribute("aria-expanded")).toBe("false");
    expect(list).toHaveBeenCalledTimes(1);
    expect(list).toHaveBeenCalledWith("mysql", "shop");
  });

  it("lists each kind in its own folder, and each folder opens alone", async () => {
    view(conn("mysql"));
    await open("procedures");
    await screen.findByText("add_order");
    expect(screen.queryByText("total")).toBeNull();
    expect(row("functions").getAttribute("aria-expanded")).toBe("false");
    await open("functions");
    expect(screen.queryByText("total")).not.toBeNull();
  });

  it("reads a database that is closed, and the server's own only when opened", async () => {
    const c = conn("mysql");
    c.schema.schemas.push({ name: "archive", tables: [] }, { name: "sys", tables: [] });
    view(c);
    await vi.waitFor(() => expect(list).toHaveBeenCalledWith("mysql", "archive"));
    expect(list).not.toHaveBeenCalledWith("mysql", "sys");
  });

  it("opens, runs and drops a routine from its menu", async () => {
    const { onOpenRoutine, onDropRoutine } = view(conn("mysql"));
    await open("procedures");
    fireEvent.contextMenu(await screen.findByText("add_order"));
    await userEvent.click(item("Run"));
    expect(onOpenRoutine).toHaveBeenLastCalledWith(expect.anything(), "shop", "procedure", "add_order", true);
    fireEvent.contextMenu(screen.getByText("add_order"));
    await userEvent.click(item("Drop"));
    expect(onDropRoutine).toHaveBeenCalledWith(expect.anything(), "shop", "procedure", "add_order");
  });

  it("offers a new routine from its folder", async () => {
    const { onOpenRoutine } = view(conn("mysql"));
    fireEvent.contextMenu(row("functions"));
    await userEvent.click(item("New function"));
    expect(onOpenRoutine).toHaveBeenCalledWith(expect.anything(), "shop", "function", null);
  });

  it("changes nothing on a read-only source", async () => {
    view(conn("mysql", true));
    fireEvent.contextMenu(row("procedures"));
    expect(off("New procedure")).toBe(true);
    await userEvent.keyboard("{Escape}");
    await open("procedures");
    fireEvent.contextMenu(await screen.findByText("add_order"));
    expect(off("Run")).toBe(true);
    expect(off("Drop")).toBe(true);
    expect(off("Open")).toBe(false);
  });
});
