import { describe, expect, it } from "vitest";
import { afterClose, afterDrop, afterSchemaDrop, afterTableAction, neighbours, tabConnId } from "@/lib/app/tabs";
import type { Tab } from "@/lib/types";

const table = (key: string, connId = "a"): Tab => ({ key, kind: "table", connId, schema: "main", table: key, title: key, view: "data" });
const history: Tab = { key: "history", kind: "history", title: "History" };
const tabs = [table("t1"), table("t2"), table("t3"), history];

describe("tab bookkeeping", () => {
  it("knows which tabs belong to a data source", () => {
    expect(tabConnId(table("t1", "x"))).toBe("x");
    expect(tabConnId(history)).toBeNull();
    expect(tabConnId(null)).toBeNull();
  });
  it("keeps the open tab when another one closes", () => {
    const r = afterClose(tabs, "t1", new Set(["t3"]));
    expect(r.rest.map((t) => t.key)).toEqual(["t1", "t2", "history"]);
    expect(r).toMatchObject({ activeKey: "t1", activeChanged: false });
  });
  it("moves to the tab now in the same place, or the one asked to be kept", () => {
    expect(afterClose(tabs, "t2", new Set(["t2"]))).toMatchObject({ activeKey: "t3", activeChanged: true });
    expect(afterClose(tabs, "history", new Set(["history"]))).toMatchObject({ activeKey: "t3" });
    expect(afterClose(tabs, "t2", new Set(["t1", "t2"]), "history")).toMatchObject({ activeKey: "history" });
  });
  it("leaves nothing open when every tab closes", () => {
    expect(afterClose([table("t1")], "t1", new Set(["t1"]))).toMatchObject({ rest: [], activeKey: null, activeChanged: true });
  });
  it("drops only a removed source's tabs and shows the last one left if the open tab went", () => {
    const mixed = [table("a1", "a"), table("b1", "b"), history, table("a2", "a")];
    expect(afterDrop(mixed, "b1", "a")).toMatchObject({ activeKey: "b1", activeChanged: false });
    const r = afterDrop(mixed, "a2", "a");
    expect(r.rest.map((t) => t.key)).toEqual(["b1", "history"]);
    expect(r).toMatchObject({ activeKey: "history", activeChanged: true });
    expect(afterDrop([table("a1", "a")], "a1", "a")).toMatchObject({ activeKey: null });
  });
  it("lists the tabs around one", () => {
    expect(neighbours(tabs, "t2")).toEqual({ left: ["t1"], right: ["t3", "history"], others: ["t1", "t3", "history"] });
  });
});

describe("table actions", () => {
  const t = (table: string, connId = "a", schema = "main"): Tab => ({
    key: `${connId}/${schema}/${table}`,
    kind: "table",
    connId,
    schema,
    table,
    title: table,
    view: "data",
    filter: { text: "id = 1", seq: 1 },
  });
  const open = [t("x"), t("y"), t("z")];

  it("closes a dropped table's tab and moves to the neighbour", () => {
    const r = afterTableAction(open, "a/main/y", "a", "main", "y", { kind: "drop_table" });
    expect(r.rest.map((x) => x.key)).toEqual(["a/main/x", "a/main/z"]);
    expect(r).toMatchObject({ activeKey: "a/main/z", activeChanged: true });
  });
  it("remounts a truncated table's tab in place", () => {
    const r = afterTableAction(open, "a/main/y", "a", "main", "y", { kind: "truncate_table" });
    expect(r.rest[1]).toMatchObject({ key: "a/main/y", epoch: 1 });
    expect(r).toMatchObject({ activeKey: "a/main/y", activeChanged: false });
    expect(afterTableAction(r.rest, "a/main/y", "a", "main", "y", { kind: "truncate_table" }).rest[1]).toMatchObject({ epoch: 2 });
  });
  it("replaces a renamed table's tab in place, without the old filter", () => {
    const r = afterTableAction(open, "a/main/y", "a", "main", "y", { kind: "rename_table", to: "w" });
    expect(r.rest[1]).toMatchObject({ key: "a/main/w", table: "w", title: "w" });
    expect(r.rest[1]).not.toHaveProperty("filter.text");
    expect(r.activeKey).toBe("a/main/w");
  });
  it("replaces a leftover tab that already has the new name", () => {
    const r = afterTableAction(open, "a/main/z", "a", "main", "y", { kind: "rename_table", to: "z" });
    expect(r.rest.map((x) => x.key)).toEqual(["a/main/x", "a/main/z"]);
    expect(r.activeKey).toBe("a/main/z");
  });
  it("never remounts a renamed tab onto a leftover's state", () => {
    const stale = [t("y"), { ...t("z"), epoch: 2 } as Tab];
    const r = afterTableAction(stale, "a/main/y", "a", "main", "y", { kind: "rename_table", to: "z" });
    expect(r.rest[0]).toMatchObject({ key: "a/main/z", epoch: 3 });
  });
  it("leaves other schemas, sources and unopened tables alone", () => {
    const others = [t("y", "b"), t("y", "a", "other")];
    const r = afterTableAction(others, "b/main/y", "a", "main", "y", { kind: "drop_table" });
    expect(r.rest).toEqual(others);
    expect(r).toMatchObject({ activeKey: "b/main/y", activeChanged: false });
  });
});

describe("dropping a schema", () => {
  const open: Tab[] = [
    table("t1"),
    { key: "diagram:a/main", kind: "diagram", connId: "a", schema: "main", title: "main diagram" },
    table("other", "b"),
    { ...(table("t2") as Extract<Tab, { kind: "table" }>), schema: "keep" },
    history,
  ];
  it("closes that schema's table and diagram tabs on that source only", () => {
    const next = afterSchemaDrop(open, "t1", "a", "main");
    expect(next.rest.map((t) => t.key)).toEqual(["other", "t2", history.key]);
    expect(next).toMatchObject({ activeKey: "other", activeChanged: true });
  });
  it("leaves the open tab alone when it is elsewhere", () => {
    expect(afterSchemaDrop(open, "t2", "a", "main")).toMatchObject({ activeKey: "t2", activeChanged: false });
  });
});

describe("routine tabs and a dropped database", () => {
  it("closes them with it", () => {
    const routine: Tab = { key: "r", kind: "routine", connId: "a", schema: "main", routineKind: "function", name: "f", title: "f" };
    expect(afterSchemaDrop([routine, history], "r", "a", "main").rest).toEqual([history]);
  });
});
