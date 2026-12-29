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

const groups = [
  { label: "extensions", objects: [{ name: "pgcrypto", detail: "1.3" }], error: null },
  { label: "roles", objects: [{ name: "app_user", detail: null }], error: null },
  { label: "users", objects: [], error: "access denied" },
];

function conn(driver: string): Conn {
  return {
    id: driver,
    sample: false,
    version: "1",
    config: { id: driver, name: `${driver} source`, driver, database: "shop", host: "localhost", port: 1, user: "u", file: "/tmp/a.db", advanced: { read_only: false } },
    schema: { version: "1", database: "shop", schemas: [{ name: driver === "sqlite" ? "main" : "public", tables: [{ name: "orders", kind: "table", columns: [] }] }] },
  } as unknown as Conn;
}

const view = (c: Conn) => {
  const onRefresh = vi.fn();
  const props = { saved: [c.config], conns: [c], activeTable: null, connecting: new Set<string>(), onRefresh } as unknown as Parameters<typeof Explorer>[0];
  const r = render(<Explorer {...props} />);
  return { onRefresh, rerender: (next: Conn) => r.rerender(<Explorer {...props} conns={[next]} />) };
};

const open = (name: string) => userEvent.click(screen.getByRole("treeitem", { name: new RegExp(`^${name}`) }));

describe("Server objects in the Explorer", () => {
  let load: ReturnType<typeof vi.spyOn>;
  beforeEach(() => {
    load = vi.spyOn(api, "serverObjects").mockResolvedValue(groups);
  });
  afterEach(() => load.mockRestore());

  it("is offered for PostgreSQL and MySQL only", () => {
    for (const d of ["postgres", "mysql"]) {
      view(conn(d));
      expect(screen.queryByText("server objects")).not.toBeNull();
      cleanup();
    }
    for (const d of ["sqlite", "mongodb", "redis"]) {
      view(conn(d));
      expect(screen.queryByText("server objects")).toBeNull();
      cleanup();
    }
  });

  it("asks for nothing until it is opened, then only once", async () => {
    view(conn("postgres"));
    expect(load).not.toHaveBeenCalled();
    await open("server objects");
    await screen.findByText("extensions");
    await open("server objects");
    await open("server objects");
    expect(load).toHaveBeenCalledTimes(1);
    expect(load).toHaveBeenCalledWith("postgres");
  });

  it("lists a group's objects once the group is opened", async () => {
    view(conn("postgres"));
    await open("server objects");
    await screen.findByText("extensions");
    expect(screen.queryByText("pgcrypto")).toBeNull();
    await open("extensions");
    expect(screen.queryByText("pgcrypto")).not.toBeNull();
    expect(screen.queryByText("1.3")).not.toBeNull();
  });

  it("says why a group could not be read", async () => {
    view(conn("postgres"));
    await open("server objects");
    await screen.findByText("users");
    await open("users");
    expect(screen.queryByText("access denied")).not.toBeNull();
  });

  it("shows a failed load and tries again when reopened", async () => {
    load.mockRejectedValueOnce({ code: "database", message: "gone away" });
    view(conn("postgres"));
    await open("server objects");
    await screen.findByText("gone away");
    await open("server objects");
    await open("server objects");
    await screen.findByText("extensions");
    expect(load).toHaveBeenCalledTimes(2);
  });

  it("loads again after the source is refreshed", async () => {
    const c = conn("postgres");
    const v = view(c);
    await open("server objects");
    await screen.findByText("extensions");
    v.rerender({ ...c, schema: { ...c.schema } });
    await screen.findByText("extensions");
    expect(load).toHaveBeenCalledTimes(2);
  });

  it("offers Refresh on the folder and Copy name on an object", async () => {
    const c = conn("postgres");
    const v = view(c);
    fireEvent.contextMenu(screen.getByText("server objects"));
    await userEvent.click(screen.getByRole("menuitem", { name: /^Refresh/ }));
    expect(v.onRefresh).toHaveBeenCalledWith(c);
    await open("server objects");
    await screen.findByText("roles");
    await open("roles");
    fireEvent.contextMenu(screen.getByText("app_user"));
    expect(screen.queryByRole("menuitem", { name: /^Copy name/ })).not.toBeNull();
  });

  it("is searched by the filter once loaded", async () => {
    view(conn("postgres"));
    await open("server objects");
    await screen.findByText("extensions");
    await userEvent.type(screen.getByRole("textbox", { name: "Filter objects" }), "pgcry");
    expect(screen.queryByText("pgcrypto")).not.toBeNull();
    expect(screen.queryByText("roles")).toBeNull();
    expect(screen.queryByText(/Nothing matches/)).toBeNull();
  });
});
