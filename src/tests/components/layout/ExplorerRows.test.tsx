// @vitest-environment jsdom
import { act, cleanup, fireEvent, render, screen } from "@testing-library/react";
import { afterEach, describe, expect, it } from "vitest";
import { Explorer } from "@/components/layout/Explorer";
import type { Conn } from "@/lib/types";
import { fakeLayout } from "../../helpers/layout";

fakeLayout();
afterEach(cleanup);

const name = (i: number) => `t${String(i).padStart(4, "0")}`;
const tables = Array.from({ length: 3000 }, (_, i) => ({ name: name(i), kind: "table", columns: [{ name: "id", data_type: "int", primary_key: true, foreign_key: false }] }));
const conn = {
  id: "c",
  sample: false,
  version: "1",
  config: { id: "c", name: "big", driver: "postgres", database: "shop", host: "h", port: 1, user: "u", advanced: { read_only: false } },
  schema: { version: "1", database: "shop", schemas: [{ name: "public", tables }] },
} as unknown as Conn;
const show = () => render(<Explorer {...({ onOpenTable: () => {}, onDisconnect: () => {} } as never as Parameters<typeof Explorer>[0])} saved={[conn.config]} conns={[conn]} activeTable={null} connecting={new Set()} />);
const items = () => screen.getAllByRole("treeitem");
const press = async (key: string) => act(async () => void fireEvent.keyDown(document.activeElement!, { key }));

describe("a schema with thousands of tables", () => {
  it("draws only the rows near what is on screen", () => {
    show();
    expect(items().length).toBeLessThan(100);
    expect(screen.getByText("t0000")).toBeTruthy();
    expect(screen.queryByText("t2999")).toBeNull();
  });

  it("says where a row sits among all of its siblings", () => {
    show();
    const first = screen.getByText("t0000").closest('[role="treeitem"]')!;
    expect([first.getAttribute("aria-posinset"), first.getAttribute("aria-setsize")]).toEqual(["1", "3000"]);
  });

  it("reaches the bottom with End, and comes back with Home", async () => {
    show();
    (screen.getByText("big").closest("button") as HTMLButtonElement).focus();
    await press("End");
    expect(document.activeElement!.textContent).toContain("server objects");
    await press("ArrowUp");
    expect(document.activeElement!.textContent).toContain("t2999");
    await press("ArrowUp");
    expect(document.activeElement!.textContent).toContain("t2998");
    await press("Home");
    expect(document.activeElement!.textContent).toContain("big");
  });

  it("opens a table's columns and steps into them", async () => {
    show();
    (screen.getByText("t0000").closest("button") as HTMLButtonElement).focus();
    await press("ArrowRight");
    await press("ArrowRight");
    expect(document.activeElement!.getAttribute("title")).toContain("id · int");
    await press("ArrowLeft");
    expect(document.activeElement!.textContent).toContain("t0000");
  });

  it("finds a table far down by filtering", () => {
    show();
    fireEvent.change(screen.getByLabelText("Filter objects"), { target: { value: "t2999" } });
    expect(screen.getByText("t2999")).toBeTruthy();
    expect(screen.queryByText("t0000")).toBeNull();
  });
});
