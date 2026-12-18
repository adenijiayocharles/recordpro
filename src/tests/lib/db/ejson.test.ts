import { describe as suite, expect, it } from "vitest";
import { describe, documentKey, documentProblem, fieldNames, idText, pretty, shellTokens, summary } from "@/lib/db/ejson";

const doc = {
  _id: { $oid: "6571a3c9e1b2f4a8d9c01a21" },
  user_id: { $numberInt: "1042" },
  big: { $numberLong: "9223372036854775807" },
  at: { $date: { $numberLong: "1765703564000" } },
  status: "active",
  tags: ["a"],
  device: { os: "macOS" },
};

suite("extended JSON", () => {
  it("names each BSON type and keeps 64-bit numbers exact", () => {
    expect(describe(doc._id)).toMatchObject({ type: "ObjectId", text: 'ObjectId("6571a3c9e1b2f4a8d9c01a21")' });
    expect(describe(doc.big)).toMatchObject({ type: "Int64", text: "9223372036854775807" });
    expect(describe(doc.at)).toMatchObject({ type: "Date", text: 'ISODate("2025-12-14T09:12:44Z")' });
    expect(describe(doc.tags)).toMatchObject({ type: "Array", text: "[ 1 item ]" });
    expect(describe(doc.device).text).toBe("{ 1 field }");
  });

  it("does not mistake an ordinary document for an extended type", () => {
    expect(describe({ $oid: "x", other: 1 }).type).toBe("Object");
    expect(describe({ $gt: 1 }).type).toBe("Object");
  });

  it("copes with a date JavaScript cannot hold", () => {
    expect(describe({ $date: { $numberLong: "9000000000000000000" } }).text).toContain("ms");
  });

  it("summarises documents and collects their fields", () => {
    expect(summary(doc, 2)).toBe('_id: ObjectId("6571a3c9e1b2f4a8d9c01a21"), user_id: 1042');
    expect(documentKey({ a: 1 }, 3)).toBe("#3");
    expect(fieldNames([{ b: 1, a: 1 }, { c: 1, a: 2 }])).toEqual(["b", "a", "c"]);
  });

  it("writes the shell form with nesting", () => {
    const text = shellTokens({ a: [{ $numberInt: "1" }], b: {} }).map((t) => t.text).join("");
    expect(text).toBe('{\n  "a": [\n    1\n  ],\n  "b": {}\n}');
  });

  it("hands an _id back as text and edits a document as indented JSON", () => {
    expect(idText(doc)).toBe('{"$oid":"6571a3c9e1b2f4a8d9c01a21"}');
    expect(idText({ name: "x" })).toBeNull();
    expect(idText([1])).toBeNull();
    expect(JSON.parse(pretty(doc))).toEqual(doc);
    expect(pretty({ a: 1 })).toBe('{\n  "a": 1\n}');
  });

  it("says why a document cannot be sent", () => {
    expect(documentProblem('{ "a": 1 }')).toBeNull();
    expect(documentProblem("  ")).toMatch(/Write a document/);
    expect(documentProblem("[1]")).toMatch(/Write a document/);
    expect(documentProblem("{ a: 1 }")).toMatch(/JSON|property|Expected/i);
  });
});
