import { describe, expect, it } from "vitest";
import type { ColumnInfo, FileInfo } from "@/lib/api";
import { autoMatch, normalize, statusOf } from "@/lib/db/importMatch";

const col = (name: string, data_type: string): ColumnInfo => ({ name, data_type, primary_key: false, foreign_key: false }) as ColumnInfo;
const info = (headers: string[], guesses: FileInfo["guesses"]): FileInfo => ({ headers, sample: [], total_rows: 1, delimiter: ",", encoding: "UTF-8", guesses });
const plain = { needs_number_cleanup: false, date_format: null } as const;

describe("import matching", () => {
  it("normalizes names", () => {
    expect(normalize("Country Code")).toBe("countrycode");
    expect(normalize("COUNTRY-code")).toBe(normalize("country_code"));
  });

  it("matches by name, once per table column, and leaves the rest to skip", () => {
    const cols = [col("name", "text"), col("country_code", "char(2)")];
    const rows = autoMatch(info(["Name", "Country Code", "Notes", "NAME"], [plain, plain, plain, plain]), cols);
    expect(rows.map((r) => r.column)).toEqual(["name", "country_code", null, null]);
    expect(statusOf(rows[2], cols).tone).toBe("skip");
    expect(statusOf(rows[0], cols)).toEqual({ text: "ok", tone: "ok" });
  });

  it("ticks clean-up only where the target type fits", () => {
    const cols = [col("mrr", "numeric"), col("notes", "text"), col("created_at", "timestamptz"), col("label", "text")];
    const g = [
      { needs_number_cleanup: true, date_format: null },
      { needs_number_cleanup: true, date_format: null },
      { needs_number_cleanup: false, date_format: "dmy" as const },
      { needs_number_cleanup: false, date_format: "dmy" as const },
    ];
    const rows = autoMatch(info(["MRR", "Notes", "Created At", "Label"], g), cols);
    expect(rows.map((r) => r.cleanNumber)).toEqual([true, false, false, false]);
    expect(rows.map((r) => r.dateFormat)).toEqual([null, null, "dmy", null]);
    expect(statusOf(rows[0], cols).text).toContain("strip");
    expect(statusOf(rows[2], cols).text).toBe("DD/MM/YYYY");
  });
});
