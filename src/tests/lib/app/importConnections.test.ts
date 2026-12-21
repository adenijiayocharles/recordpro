import { describe, expect, it } from "vitest";
import type { ImportCandidate, ImportFound } from "@/lib/api";
import { addressOf, defaultSelection, groupFound, importLabel } from "@/lib/app/importConnections";

const cand = (over: Partial<ImportCandidate> = {}): ImportCandidate => ({
  name: "n",
  driver: "postgres",
  host: "db.example.com",
  port: 5432,
  database: "shop",
  user: "u",
  file: null,
  existing: false,
  ...over,
});
const found = (over: Partial<ImportFound>): ImportFound => ({ tool: "dbeaver", path: "/a", items: [], skipped: 0, error: null, ...over });

describe("groupFound", () => {
  it("merges files of one tool and keeps a fixed tool order", () => {
    const groups = groupFound([
      found({ tool: "pgadmin", path: "/p", items: [cand()] }),
      found({ tool: "datagrip", path: "/d1", items: [cand(), cand()], skipped: 1 }),
      found({ tool: "datagrip", path: "/d2", items: [cand()], skipped: 2 }),
    ]);
    expect(groups.map((g) => [g.tool, g.label, g.items.length, g.skipped, g.files.length])).toEqual([
      ["datagrip", "DataGrip", 3, 3, 2],
      ["pgadmin", "pgAdmin", 1, 0, 1],
    ]);
  });

  it("counts a file chosen twice once, and keeps read errors", () => {
    const groups = groupFound([found({ path: "/x", items: [cand()] }), found({ path: "/x", items: [cand()] }), found({ path: "/y", error: "bad" })]);
    expect(groups).toHaveLength(1);
    expect(groups[0].items).toHaveLength(1);
    expect(groups[0].errors).toEqual(["bad"]);
  });

  it("is empty when nothing was found", () => {
    expect(groupFound([])).toEqual([]);
  });
});

describe("defaultSelection", () => {
  const group = (tool: "dbeaver" | "datagrip", items: ImportCandidate[]) => groupFound([found({ tool, path: "/f", items })])[0];
  it("ticks what is not saved yet", () => {
    expect([...defaultSelection(group("dbeaver", [cand(), cand({ existing: true }), cand()]))]).toEqual([0, 2]);
    expect(defaultSelection(group("dbeaver", [])).size).toBe(0);
  });
  it("ticks nothing from DataGrip, whose sources come from project folders", () => {
    expect(defaultSelection(group("datagrip", [cand(), cand()])).size).toBe(0);
  });
  it("remembers which file each connection came from", () => {
    const g = groupFound([found({ path: "/a/x.json", items: [cand()] }), found({ path: "/b/y.json", items: [cand()] })])[0];
    expect(g.items.map((i) => i.source)).toEqual(["/a/x.json", "/b/y.json"]);
  });
});

describe("addressOf", () => {
  it("writes host, port and database, or the file", () => {
    expect(addressOf(cand())).toBe("db.example.com:5432 / shop");
    expect(addressOf(cand({ database: "" }))).toBe("db.example.com:5432");
    expect(addressOf(cand({ host: "::1" }))).toBe("[::1]:5432 / shop");
    expect(addressOf(cand({ driver: "sqlite", host: "", port: 0, file: "/a/b.db" }))).toBe("/a/b.db");
  });
});

describe("importLabel", () => {
  it("agrees with the count", () => {
    expect([importLabel(1), importLabel(0), importLabel(7)]).toEqual(["Import 1 connection", "Import 0 connections", "Import 7 connections"]);
  });
});
