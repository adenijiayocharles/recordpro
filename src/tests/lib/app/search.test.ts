import { describe, expect, it } from "vitest";
import type { ConnectionConfig } from "@/lib/api";
import { buildIndex, matchItem, pieces, search, type Item } from "@/lib/app/search";
import type { Conn } from "@/lib/types";

const col = (name: string, data_type = "int") => ({ name, data_type, not_null: false, primary_key: false, foreign_key: false, default_value: null });
const config = { id: "c1", name: "shop", driver: "sqlite", file: "/data/shop.db" } as unknown as ConnectionConfig;
const conn = {
  id: "c1",
  config,
  sample: false,
  version: "3",
  schema: {
    database: "main",
    schemas: [
      {
        name: "main",
        tables: [
          { name: "customers", kind: "table", columns: [col("id"), col("name", "text")] },
          { name: "customers_archive", kind: "table", columns: [col("customer_id")] },
          { name: "orders", kind: "table", columns: [col("id"), col("customer_id")] },
        ],
      },
    ],
  },
} as unknown as Conn;

describe("search", () => {
  const index = buildIndex([conn], [config], true);

  it("indexes tables, columns, files and actions", () => {
    const groups = new Set(index.map((i) => i.group));
    expect([...groups].sort()).toEqual(["actions", "columns", "files", "tables"]);
    expect(index.find((i) => i.group === "files")?.label).toBe("shop.db");
    // Without an open SQL source, the actions that need one are left out.
    expect(buildIndex([], [], false).some((i) => i.label.startsWith("New query"))).toBe(false);
  });
  it("ranks a name that starts with the text above one that only contains it", () => {
    const r = search(index, "cust", "tables");
    expect(r.flat.map((h) => h.label)).toEqual(["customers", "customers_archive"]);
    const cols = search(index, "cust", "columns").flat.map((h) => h.label);
    expect(cols).toContain("orders.customer_id");
    expect(cols).toContain("customers_archive.customer_id");
  });
  it("matches a column on its own name first, and all words must be present", () => {
    const a = matchItem(index.find((i) => i.label === "orders.customer_id")!, "cust")!;
    expect(a.marks).toEqual([[7, 11]]);
    expect(search(index, "orders cust", "columns").flat.map((h) => h.label)).toEqual(["orders.customer_id"]);
    expect(search(index, "zzz", "all").flat).toEqual([]);
  });
  it("shows a few of each kind on All, and everything on a tab, with the true total", () => {
    const many: Item[] = Array.from({ length: 9 }, (_, i) => ({ group: "tables", label: `t${i}`, nameFrom: 0, detail: "", target: { kind: "file", configId: "x" } }));
    const all = search(many, "t", "all");
    expect(all.groups[0].hits).toHaveLength(5);
    expect(all.groups[0].total).toBe(9);
    expect(search(many, "t", "tables").groups[0].hits).toHaveLength(9);
  });
  it("cuts a label into highlighted pieces", () => {
    expect(pieces("customers", [[0, 4]])).toEqual([{ text: "cust", on: true }, { text: "omers", on: false }]);
    expect(pieces("abc", [])).toEqual([{ text: "abc", on: false }]);
  });
});
