import { describe, expect, it } from "vitest";
import { formatOrderBy, parseOrderBy } from "@/lib/db/orderBy";

const cols = ["id", "Name", "order date"];

describe("orderBy", () => {
  it("reads a column with an optional direction", () => {
    expect(parseOrderBy("id", cols)).toEqual({ ok: true, sort: { column: "id", dir: "asc" } });
    expect(parseOrderBy("  name  desc ", cols)).toEqual({ ok: true, sort: { column: "Name", dir: "desc" } });
    expect(parseOrderBy('"order date" DESC', cols)).toEqual({ ok: true, sort: { column: "order date", dir: "desc" } });
    expect(parseOrderBy("", cols)).toEqual({ ok: true, sort: null });
  });
  it("explains what is wrong", () => {
    expect(parseOrderBy("nope", cols)).toEqual({ ok: false, error: "No column called nope" });
    expect(parseOrderBy("id, name", cols).ok).toBe(false);
    expect(parseOrderBy("id; drop", cols).ok).toBe(false);
    expect(parseOrderBy("id sideways", cols).ok).toBe(false);
  });
  it("writes a sort back the way it can be read", () => {
    expect(formatOrderBy(null)).toBe("");
    expect(formatOrderBy({ column: "id", dir: "desc" })).toBe("id DESC");
    const s = { column: "order date", dir: "asc" as const };
    expect(formatOrderBy(s)).toBe('"order date" ASC');
    expect(parseOrderBy(formatOrderBy(s), cols)).toEqual({ ok: true, sort: s });
  });
});
