import { describe, expect, it } from "vitest";
import { formatLength, formatTtl, kindLabel, prettyText } from "@/lib/db/redis";

describe("redis helpers", () => {
  it("writes a time to live", () => {
    expect(formatTtl(-1)).toBe("No expiry");
    expect(formatTtl(41_000)).toBe("41s");
    expect(formatTtl(1_694_000)).toBe("28m 14s");
    expect(formatTtl(63_000)).toBe("1m 03s");
    expect(formatTtl(3_700_000)).toBe("1h 1m");
    expect(formatTtl(90_000_000)).toBe("1d 1h");
    expect(formatTtl(500)).toBe("1s");
  });

  it("names lengths by type", () => {
    expect(formatLength("hash", 6)).toBe("6 fields");
    expect(formatLength("string", 1)).toBe("1 byte");
    expect(formatLength("zset", 500)).toBe("500 members");
    expect(formatLength("list", 1234)).toBe("1,234 items");
  });

  it("badges and pretty text", () => {
    expect(kindLabel("string")).toBe("STR");
    expect(kindLabel("zset")).toBe("ZSET");
    expect(prettyText('{"a":1}')).toBe('{\n  "a": 1\n}');
    expect(prettyText("{not json")).toBe("{not json");
    expect(prettyText("17")).toBe("17");
  });
});
