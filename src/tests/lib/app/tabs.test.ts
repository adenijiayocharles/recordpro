import { describe, expect, it } from "vitest";
import { afterClose, afterDrop, neighbours, tabConnId } from "@/lib/app/tabs";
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
