import { describe, expect, it } from "vitest";
import type { ColumnInfo } from "@/lib/api";
import { toInsertSql } from "@/lib/grid/copyFormats";

const col = (name: string): ColumnInfo => ({ name, data_type: "int", not_null: false }) as ColumnInfo;
const block = { columns: [col("id"), col("twice")], rows: [["1", "2"]] };

describe("Copy as SQL for columns the database fills in", () => {
  it("leaves out generated columns", () => {
    expect(toInsertSql("sqlite", '"t"', block, [{ name: "twice", generated: "generated" }])).toBe('INSERT INTO "t" ("id") VALUES (1);');
  });

  it("overrides PostgreSQL identity columns, and only there", () => {
    const filled = [{ name: "id", generated: "identity" }];
    expect(toInsertSql("postgres", '"t"', block, filled)).toBe('INSERT INTO "t" ("id", "twice") OVERRIDING SYSTEM VALUE VALUES (1, 2);');
    expect(toInsertSql("mysql", "`t`", block, filled)).toBe("INSERT INTO `t` (`id`, `twice`) VALUES (1, 2);");
  });
});
