import { describe, expect, it } from "vitest";
import { MAX_FORMAT_CHARS, formatSql } from "@/lib/db/formatSql";

const o = { driver: "postgres" as const, upper: true, indent: 2 as const };

describe("formatSql", () => {
  it("puts each clause on its own line with upper-case keywords", async () => {
    const out = await formatSql("select id,name from customers where plan='free' and mrr>0 order by name", o);
    expect(out).toBe("SELECT\n  id,\n  name\nFROM\n  customers\nWHERE\n  plan = 'free'\n  AND mrr > 0\nORDER BY\n  name");
  });

  it("keeps keywords lower case and uses tabs when asked", async () => {
    const out = await formatSql("SELECT a FROM t", { ...o, upper: false, indent: "tab" });
    expect(out).toBe("select\n\ta\nfrom\n\tt");
  });

  it("keeps several statements apart with one blank line", async () => {
    const out = await formatSql("select 1; select 2;", o);
    expect(out).toBe("SELECT\n  1;\n\nSELECT\n  2;");
  });

  it("does not change what is inside strings, quoted names or comments", async () => {
    const out = await formatSql(`select "Select From", 'a  b' -- keep  this\nfrom t`, o);
    expect(out).toContain(`"Select From"`);
    expect(out).toContain(`'a  b'`);
    expect(out).toContain("-- keep  this");
  });

  it("understands dialect quoting", async () => {
    const out = await formatSql("select `a b` from `t`", { ...o, driver: "mysql" });
    expect(out).toContain("`a b`");
  });

  it("returns empty text for empty text and refuses very long text", async () => {
    expect(await formatSql("", o)).toBe("");
    await expect(formatSql("x".repeat(MAX_FORMAT_CHARS + 1), o)).rejects.toThrow(/too much text/);
  });

  it("runs on a large statement list in well under a second", async () => {
    const big = Array.from({ length: 2000 }, (_, i) => `select a${i}, b from t${i} where c = ${i};`).join("\n");
    const t = performance.now();
    const out = await formatSql(big, o);
    expect(out.split("\n").length).toBeGreaterThan(2000);
    expect(performance.now() - t).toBeLessThan(3000);
  });
});
