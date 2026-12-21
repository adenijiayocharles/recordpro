import { describe, expect, it } from "vitest";
import { parseGrid, toInList, toInsertSql, toJson, toMarkdown, toTsv } from "@/lib/grid/copyFormats";
import type { ColumnInfo } from "@/lib/api";

const col = (name: string, data_type: string) => ({ name, data_type, not_null: false, primary_key: false }) as ColumnInfo;
const columns = [col("id", "bigint"), col("note", "text"), col("ok", "boolean")];
const rows = [
  [1, "a|b\nc", "true"],
  ["9007199254740993", null, "false"],
];

describe("copy formats", () => {
  it("TSV has a header, quotes awkward text and guards spreadsheet formulas", () => {
    expect(toTsv({ columns, rows })).toBe('id\tnote\tok\n1\t"a|b\nc"\ttrue\n9007199254740993\t\tfalse');
    const t = toTsv({ columns: [col("x", "text")], rows: [["=1+1"], ["-5"], ["@sum"], ["say \"hi\""], ["+x"]] });
    expect(t.split("\n").slice(1)).toEqual(["'=1+1", "-5", "'@sum", '"say ""hi"""', "'+x"]);
  });

  it("JSON makes numbers and booleans only where they survive the trip", () => {
    const out = JSON.parse(toJson({ columns, rows }));
    expect(out[0]).toEqual({ id: 1, note: "a|b\nc", ok: true });
    // Too big for a JSON number: kept as text rather than rounded.
    expect(out[1]).toEqual({ id: "9007199254740993", note: null, ok: false });
  });

  it("Markdown escapes pipes and line breaks", () => {
    expect(toMarkdown({ columns, rows })).toBe("| id | note | ok |\n| --- | --- | --- |\n| 1 | a\\|b<br>c | true |\n| 9007199254740993 | NULL | false |");
  });

  it("INSERT statements quote per database", () => {
    const sql = toInsertSql("mysql", "`shop`.`t`", { columns: [col("id", "int"), col("n", "text")], rows: [[1, "it's \\"], [2, null]] });
    expect(sql).toBe("INSERT INTO `shop`.`t` (`id`, `n`) VALUES (1, 'it''s \\\\');\nINSERT INTO `shop`.`t` (`id`, `n`) VALUES (2, NULL);");
    expect(toInsertSql("postgres", `"t"`, { columns: [col("n", "text")], rows: [["x"]] })).toBe(`INSERT INTO "t" ("n") VALUES ('x');`);
  });

  it("IN lists skip NULLs and never match everything", () => {
    expect(toInList("postgres", col("s", "text"), ["a", null, "b'c"])).toBe("('a', 'b''c')");
    expect(toInList("postgres", col("id", "int"), ["1", "2"])).toBe("(1, 2)");
    expect(toInList("postgres", col("id", "int"), [null])).toBe("(NULL)");
  });

  it("reads a pasted block by lines and tabs", () => {
    expect(parseGrid("a\tb\nc\td\n")).toEqual([["a", "b"], ["c", "d"]]);
    expect(parseGrid("a\r\nb")).toEqual([["a"], ["b"]]);
    expect(parseGrid("one")).toEqual([["one"]]);
    expect(parseGrid("")).toEqual([[""]]);
  });
});
