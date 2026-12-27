import { describe, expect, it } from "vitest";
import type { Cell, ColumnInfo } from "@/lib/api";
import { DEFAULTS } from "@/lib/app/settings";
import { cellText as shown } from "@/lib/grid/cellDisplay";
import { toInList, toInsertSql, toJson, toMarkdown, toTsv } from "@/lib/grid/copyFormats";
import { quickCondition } from "@/lib/db/quickFilter";
import { cellText, editCell, keyOf } from "@/lib/db/edits";
import { binaryText, fromText } from "@/lib/grid/binary";

const col = (name: string): ColumnInfo => ({ name, data_type: "varbinary(8)", not_null: false, primary_key: false, foreign_key: false });
const bytes: Cell = { $binary: 2, $hex: "0AFF" };
const long: Cell = { $binary: 40000 };

describe("binary cells", () => {
  it("shows them the way the Binary setting asks", () => {
    expect(shown(bytes, "text", col("b"), DEFAULTS)).toBe("\\x0AFF");
    expect(shown(bytes, "text", col("b"), { ...DEFAULTS, binaryAs: "size" })).toBe("<binary 2 bytes>");
    expect(shown(long, "text", col("b"), DEFAULTS)).toBe("<binary 40000 bytes>");
  });

  it("copies the bytes, as a literal in SQL", () => {
    const block = { columns: [col("b")], rows: [[bytes]] };
    expect(toTsv(block)).toBe("b\n0x0AFF");
    expect(toMarkdown(block)).toContain("| 0x0AFF |");
    expect(JSON.parse(toJson(block))).toEqual([{ b: "0x0AFF" }]);
    expect(toInsertSql("mysql", "`t`", block)).toBe("INSERT INTO `t` (`b`) VALUES (X'0AFF');");
    expect(toInList("sqlite", col("b"), [bytes])).toBe("(X'0AFF')");
    expect(quickCondition("mysql", col("b"), "eq", bytes)).toBe("`b` = X'0AFF'");
  });

  it("writes SQL that fails to run rather than standing text in for bytes it does not have", () => {
    expect(toInsertSql("mysql", "`t`", { columns: [col("b")], rows: [[long]] })).toContain("VALUES (<binary 40000 bytes>)");
  });

  it("keeps the value itself in keys and edits", () => {
    expect(cellText(bytes)).toEqual(bytes);
    const key = [{ column: "id", value: cellText(bytes) }];
    expect(keyOf(key)).not.toBe(keyOf([{ column: "id", value: cellText({ $binary: 2, $hex: "0000" }) }]));
    expect(editCell([], key, "n", "a", "b")).toEqual([{ kind: "update", key, set: [{ column: "n", value: "b" }], expect: [{ column: "n", cell: "a" }] }]);
  });
});

describe("text typed over binary", () => {
  it("reads 0x… as bytes only where bytes are expected", () => {
    expect(fromText("0x0aff", "varbinary(8)", null)).toEqual(bytes);
    expect(fromText("0x0AFF", "", bytes)).toEqual(bytes);
    expect(fromText("0x0AFF", "varchar(8)", "a")).toBe("0x0AFF");
    expect(fromText("0x0A F", "blob", bytes)).toBe("0x0A F");
  });

  it("never saves the size label of a value it could not send as if it were the value", () => {
    expect(fromText("<binary 40000 bytes>", "longblob", long)).toEqual(long);
    expect(fromText("<binary 40000 bytes>", "text", "a")).toBe("<binary 40000 bytes>");
  });

  it("drops an edit that puts the same bytes back", () => {
    const key = [{ column: "id", value: "1" }];
    expect(editCell([], key, "b", bytes, { $binary: 2, $hex: "0AFF" })).toEqual([]);
  });
});

describe("infinite numbers", () => {
  const inf: Cell = { $real: "-Infinity" };
  const column: ColumnInfo = { ...col("r"), data_type: "REAL" };

  it("shows and copies them by name, and as a number in SQLite", () => {
    expect(shown(inf, "money", column, DEFAULTS)).toBe("-Infinity");
    expect(toTsv({ columns: [column], rows: [[inf]] })).toBe("r\n-Infinity");
    expect(JSON.parse(toJson({ columns: [column], rows: [[inf]] }))).toEqual([{ r: "-Infinity" }]);
    expect(quickCondition("sqlite", column, "eq", inf)).toBe('"r" = -9e999');
  });

  it("keeps them as numbers in edits", () => {
    expect(cellText(inf)).toEqual(inf);
    expect(fromText("-Infinity", "REAL", inf)).toEqual(inf);
    expect(fromText("-Infinity", "TEXT", "a")).toBe("-Infinity");
    expect(editCell([], [{ column: "id", value: "1" }], "r", inf, { $real: "-Infinity" })).toEqual([]);
  });
});

describe("a text value too large to be sent", () => {
  const cut = { $binary: 2000000, $text: true, $check: "AB" };
  it("says it is text", () => expect(binaryText(cut)).toBe("<text 2000000 bytes>"));
  it("stays without its contents when copied and pasted back", () => expect(fromText("<text 2000000 bytes>", "text", "a")).toEqual({ $binary: 2000000 }));
  it("is replaced by typed text, never read as bytes", () => expect(fromText("0x41", "varchar", cut)).toBe("0x41"));
});
