// @vitest-environment jsdom
import { cleanup, fireEvent, render, screen } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, describe, expect, it, vi } from "vitest";
import { Explorer } from "@/components/layout/Explorer";
import type { Conn } from "@/lib/types";
import { fakeLayout } from "../../helpers/layout";

fakeLayout();
afterEach(cleanup);

const table = (name: string, kind: "table" | "view") => ({ name, kind, columns: [] });
function conn(driver: string, over: { read_only?: boolean; database?: string } = {}): Conn {
  return {
    id: driver,
    sample: false,
    version: "1",
    config: { id: driver, name: `${driver} source`, driver, database: over.database ?? "shop", host: "localhost", port: 1, user: "u", file: "/tmp/a.db", advanced: { read_only: !!over.read_only } },
    schema: { version: "1", database: "shop", schemas: [{ name: driver === "sqlite" ? "main" : "public", tables: [table("orders", "table"), table("paid", "view")] }] },
  } as unknown as Conn;
}
function setup(c: Conn) {
  const props = new Proxy({ saved: [c.config], conns: [c], activeTable: null, connecting: new Set<string>() } as Record<string, unknown>, {
    get: (t, key: string) => (key in t ? t[key] : key.startsWith("on") ? (t[key] = vi.fn()) : undefined),
  });
  // Spread would drop the handlers made on demand, so each is named.
  const handlers = Object.fromEntries(["onNewView", "onNewSchema", "onExportSchema", "onDropSchema"].map((n) => [n, props[n]]));
  render(<Explorer {...(props as never as Parameters<typeof Explorer>[0])} saved={[c.config]} conns={[c]} activeTable={null} connecting={new Set()} {...handlers} />);
  return handlers as Record<string, ReturnType<typeof vi.fn>>;
}
const rightClick = (text: string) => fireEvent.contextMenu(screen.getByText(text));
const item = (name: string) => screen.queryByRole("menuitem", { name: new RegExp(`^${name}`) }) as HTMLButtonElement | null;

describe("New view in the Explorer", () => {
  it("is offered on a schema", async () => {
    const c = conn("postgres");
    const h = setup(c);
    rightClick("public");
    await userEvent.click(item("New view…")!);
    expect(h.onNewView).toHaveBeenCalledWith(c, "public");
  });
  it("is offered on a SQLite source, which has no schema level", async () => {
    const c = conn("sqlite");
    const h = setup(c);
    rightClick("sqlite source");
    await userEvent.click(item("New view…")!);
    expect(h.onNewView).toHaveBeenCalledWith(c, "main");
  });
  it("is disabled on a read-only source", () => {
    setup(conn("postgres", { read_only: true }));
    rightClick("public");
    expect(item("New view…")!.getAttribute("aria-disabled")).toBe("true");
  });
});

const off = (name: string) => item(name)!.getAttribute("aria-disabled") === "true";

describe("New schema in the Explorer", () => {
  it("is offered on a PostgreSQL source", async () => {
    const c = conn("postgres");
    const h = setup(c);
    rightClick("postgres source");
    await userEvent.click(item("New schema…")!);
    expect(h.onNewSchema).toHaveBeenCalledWith(c);
  });
  it("needs a MySQL source that names no database", () => {
    setup(conn("mysql"));
    rightClick("mysql source");
    expect(off("New database…")).toBe(true);
    cleanup();
    setup(conn("mysql", { database: "" }));
    rightClick("mysql source");
    expect(off("New database…")).toBe(false);
  });
  it("is off on SQLite and read-only sources", () => {
    setup(conn("sqlite"));
    rightClick("sqlite source");
    expect(off("New schema…")).toBe(true);
    cleanup();
    setup(conn("postgres", { read_only: true }));
    rightClick("postgres source");
    expect(off("New schema…")).toBe(true);
  });
});

describe("Export schema in the Explorer", () => {
  it("is offered on a schema, read-only or not", async () => {
    const c = conn("postgres", { read_only: true });
    const h = setup(c);
    rightClick("public");
    await userEvent.click(item("Export…")!);
    expect(h.onExportSchema).toHaveBeenCalledWith(c, "public");
  });
  it("is offered on a SQLite source", async () => {
    const c = conn("sqlite");
    const h = setup(c);
    rightClick("sqlite source");
    await userEvent.click(item("Export…")!);
    expect(h.onExportSchema).toHaveBeenCalledWith(c, "main");
  });
});

describe("Drop schema in the Explorer", () => {
  it("is called a schema on PostgreSQL and a database on MySQL", async () => {
    const c = conn("postgres");
    const h = setup(c);
    rightClick("public");
    expect(item("Drop database…")).toBeNull();
    await userEvent.click(item("Drop schema…")!);
    expect(h.onDropSchema).toHaveBeenCalledWith(c, c.schema.schemas[0]);
    cleanup();
    setup(conn("mysql", { database: "" }));
    rightClick("public");
    expect(off("Drop database…")).toBe(false);
  });
  it("is off on read-only sources and a MySQL source that names a database", () => {
    setup(conn("postgres", { read_only: true }));
    rightClick("public");
    expect(off("Drop schema…")).toBe(true);
    cleanup();
    setup(conn("mysql"));
    rightClick("public");
    expect(off("Drop database…")).toBe(true);
  });
});

describe("moving through the Explorer with the arrow keys", () => {
  const press = (key: string) => fireEvent.keyDown(document.activeElement!, { key });
  const at = () => document.activeElement!.textContent;

  it("goes up and down, and opens and closes what has children", () => {
    setup(conn("postgres"));
    (screen.getByText("postgres source").closest("button") as HTMLButtonElement).focus();
    press("ArrowDown");
    expect(at()).toContain("public");
    press("ArrowDown");
    expect(at()).toContain("tables");
    press("ArrowDown");
    expect(at()).toContain("orders");
    press("ArrowUp");
    expect(at()).toContain("tables");
    press("ArrowLeft");
    expect(screen.queryByText("orders")).toBeNull();
    press("ArrowRight");
    expect(screen.getByText("orders")).toBeTruthy();
    press("ArrowRight");
    expect(at()).toContain("orders");
    press("ArrowLeft");
    expect(at()).toContain("tables");
    press("Home");
    expect(at()).toContain("postgres source");
  });
});
