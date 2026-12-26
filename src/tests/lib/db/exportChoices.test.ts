import { describe, expect, it } from "vitest";
import type { ExportInfo } from "@/lib/api";
import { enabledKinds, initialKinds, missingNeeds } from "@/lib/db/exportChoices";

const info: ExportInfo = {
  kinds: [
    { kind: "tables", count: 3 },
    { kind: "views", count: 1 },
    { kind: "sequences", count: 2 },
    { kind: "grants", count: 1 },
  ],
  needs: [["views", "tables"]],
  not_included: [],
};

describe("export choices", () => {
  it("ticks everything but grants and owners to begin with", () => {
    expect([...initialKinds(info)]).toEqual(["tables", "views", "sequences"]);
  });
  it("lets data only choose tables and sequences", () => {
    expect([...enabledKinds(info, "data")]).toEqual(["tables", "sequences"]);
    expect([...enabledKinds(info, "structure")]).toEqual(["tables", "views", "sequences", "grants"]);
  });
  it("says which ticked kind uses an unticked one", () => {
    expect(missingNeeds(info, new Set(["views"]), "structure")).toEqual(["Views use tables, which are not ticked."]);
    expect(missingNeeds(info, new Set(["views", "tables"]), "structure")).toEqual([]);
    expect(missingNeeds(info, new Set(["tables"]), "structure")).toEqual([]);
    // Data only creates nothing, so nothing can be missing what it uses.
    expect(missingNeeds(info, new Set(["views"]), "data")).toEqual([]);
  });
});
