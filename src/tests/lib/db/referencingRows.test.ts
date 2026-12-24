import { describe, expect, it } from "vitest";
import { referencingRows } from "@/lib/db/followRef";
import type { ForeignKey, SchemaInfo } from "@/lib/api";

const fk = (from_schema: string, from_table: string, from_columns: string[], to_columns: string[]): ForeignKey => ({
  name: "k", from_schema, from_table, from_columns, to_schema: "public", to_table: "customers", to_columns, on_delete: "NO ACTION", on_update: "NO ACTION",
});
const table = (name: string, columns: [string, string][]) => ({ name, kind: "table" as const, columns: columns.map(([n, t]) => ({ name: n, data_type: t, not_null: false, primary_key: false, foreign_key: false })) });
const schemas: SchemaInfo[] = [
  { name: "public", tables: [table("orders", [["customer_id", "integer"], ["region", "text"]])] },
  { name: "audit", tables: [table("log", [["who", "text"]])] },
];
const row: Record<string, string | null> = { id: "7", region: "eu", email: null };
const value = (c: string) => row[c];

describe("referencingRows", () => {
  it("filters the referencing table by this row's values", () => {
    expect(referencingRows("postgres", [fk("public", "orders", ["customer_id"], ["id"])], schemas, "public", value)).toEqual([
      { label: "orders (customer_id)", schema: "public", table: "orders", filter: '"customer_id" = 7' },
    ]);
  });
  it("matches every column of a composite key", () => {
    const [r] = referencingRows("postgres", [fk("public", "orders", ["customer_id", "region"], ["id", "region"])], schemas, "public", value);
    expect(r).toMatchObject({ label: "orders (customer_id, region)", filter: `"customer_id" = 7 AND "region" = 'eu'` });
  });
  it("names the schema of a table elsewhere", () => {
    const [r] = referencingRows("postgres", [fk("audit", "log", ["who"], ["id"])], schemas, "public", value);
    expect(r).toMatchObject({ label: "audit.log (who)", filter: `"who" = '7'` });
  });
  it("leaves out a key with an empty value and a table the explorer does not have", () => {
    const keys = [fk("public", "orders", ["region"], ["email"]), fk("public", "hidden", ["x"], ["id"])];
    expect(referencingRows("postgres", keys, schemas, "public", value)).toEqual([]);
  });
});
