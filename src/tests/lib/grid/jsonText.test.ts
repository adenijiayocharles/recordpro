import { describe, expect, it } from "vitest";
import { highlightJson, isJsonColumn, jsonProblem, layoutJson, openJson } from "@/lib/grid/jsonText";

describe("json text", () => {
  it("spots JSON columns by their declared type", () => {
    for (const t of ["json", "jsonb", "JSON", "json[]"]) expect(isJsonColumn({ data_type: t })).toBe(true);
    for (const t of ["text", "varchar(20)", "", "int"]) expect(isJsonColumn({ data_type: t })).toBe(false);
  });

  it("says why text is not JSON, and accepts all JSON value kinds", () => {
    expect(jsonProblem('{"a": 1}')).toBeNull();
    for (const ok of ["1", '"x"', "null", "true", "[]", "[1, 2]"]) expect(jsonProblem(ok)).toBeNull();
    expect(jsonProblem("")).toMatch(/Empty/);
    expect(jsonProblem("   ")).toMatch(/Empty/);
    expect(jsonProblem("{a: 1}")).not.toBeNull();
    expect(jsonProblem('{"a": 1,}')).not.toBeNull();
  });

  it("lays out and compacts without touching the values", () => {
    const text = '{"a":1,"b":[1,2,{"c":null}],"d":{},"e":[],"s":"x, y: {z}"}';
    expect(layoutJson(text, 2)).toBe('{\n  "a": 1,\n  "b": [\n    1,\n    2,\n    {\n      "c": null\n    }\n  ],\n  "d": {},\n  "e": [],\n  "s": "x, y: {z}"\n}');
    expect(layoutJson(layoutJson(text, 2), null)).toBe(text);
    expect(layoutJson('{"a":1}', "tab")).toBe('{\n\t"a": 1\n}');
  });

  it("keeps numbers and escapes exactly as written", () => {
    const text = '{"big": 9007199254740993, "n": 1.10, "e": 1E+2, "q": "say \\"hi\\" \\\\ \\u00e9"}';
    const compact = layoutJson(text, null);
    expect(compact).toBe('{"big":9007199254740993,"n":1.10,"e":1E+2,"q":"say \\"hi\\" \\\\ \\u00e9"}');
    expect(layoutJson(compact, 2)).toContain("9007199254740993");
    expect(JSON.stringify(JSON.parse(text))).not.toContain("9007199254740993"); // what we avoid
  });

  it("leaves text that is not JSON alone, and opens NULL as empty", () => {
    expect(layoutJson("{oops", 2)).toBe("{oops");
    expect(openJson(null)).toBe("");
    expect(openJson(undefined)).toBe("");
    expect(openJson('{"a":1}')).toBe('{\n  "a": 1\n}');
    expect(openJson("not json")).toBe("not json");
  });
});

describe("highlightJson", () => {
  it("colours keys, strings, numbers and literals, and gives the text back", () => {
    const text = '{"a": [1, -2.5e3, "x\\"y", true, null], "b": false}';
    const runs = highlightJson(text);
    expect(runs.map((r) => r.text).join("")).toBe(text);
    const of = (kind: string) => runs.filter((r) => r.kind === kind).map((r) => r.text);
    expect(of("key")).toEqual(['"a"', '"b"']);
    expect(of("string")).toEqual(['"x\\"y"']);
    expect(of("number")).toEqual(["1", "-2.5e3"]);
    expect(of("literal")).toEqual(["true", "null", "false"]);
  });
  it("copes with half-typed text", () => {
    const text = '{"a": "unfinished';
    const runs = highlightJson(text);
    expect(runs.map((r) => r.text).join("")).toBe(text);
    expect(highlightJson("").length).toBe(0);
  });
});
