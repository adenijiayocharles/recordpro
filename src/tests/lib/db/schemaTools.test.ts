import { describe, expect, it } from "vitest";
import type { ForeignKey, PlanNode, TableInfo } from "@/lib/api";
import type { Layout } from "@/lib/db/schemaTools";
import { moveCards, sanitizePositions, flameBlocks, columnWidths, ddlHeader, edgePath, edgeRoute, pathThrough, routeAll, verticalSegments, flattenPlan, formatBytes, formatMs, layoutDiagram, missingIndexHint, tokenize } from "@/lib/db/schemaTools";

const col = (name: string, pk = false, fk = false) => ({ name, data_type: "int", not_null: false, primary_key: pk, foreign_key: fk });
const table = (name: string, cols = [col("id", true)]): TableInfo => ({ name, kind: "table", columns: cols });
const fk = (from: string, to: string, fc = "x_id", tc = "id"): ForeignKey => ({
  name: `${from}_fk`, from_schema: "s", from_table: from, from_columns: [fc], to_schema: "s", to_table: to, to_columns: [tc], on_delete: "NO ACTION", on_update: "NO ACTION",
});
const node = (label: string, o: Partial<PlanNode> = {}): PlanNode => ({
  label, detail: null, est_rows: null, actual_rows: null, self_ms: null, total_ms: null, loops: null, extra: [], children: [], ...o,
});

describe("formatBytes / formatMs", () => {
  it("scales units", () => {
    expect(formatBytes(null)).toBe("—");
    expect(formatBytes(512)).toBe("512 B");
    expect(formatBytes(1536)).toBe("1.5 kB");
    expect(formatBytes(5 * 1024 * 1024)).toBe("5.0 MB");
    expect(formatBytes(300 * 1024 ** 3)).toBe("300 GB");
    expect(formatMs(0.123)).toBe("0.12 ms");
    expect(formatMs(12.34)).toBe("12.3 ms");
    expect(formatMs(2500)).toBe("2.50 s");
    expect(formatMs(null)).toBe("—");
  });
});

describe("tokenize", () => {
  const kinds = (s: string) => tokenize(s).filter((t) => t.kind !== "plain").map((t) => `${t.kind}:${t.text}`);
  it("tells keywords, names, strings and numbers apart", () => {
    expect(kinds(`CREATE TABLE "My Table" (id int NOT NULL DEFAULT 'it''s', n numeric(10,2))`)).toEqual([
      "kw:CREATE", "kw:TABLE", 'ident:"My Table"', "type:int", "kw:NOT", "kw:NULL", "kw:DEFAULT", "str:'it''s'", "type:numeric", "num:10", "num:2",
    ]);
  });
  it("treats -- as a comment to the end of the line and keeps every character", () => {
    const line = "id int -- NOT NULL 'x";
    expect(kinds(line)).toEqual(["type:int", "comment:-- NOT NULL 'x"]);
    expect(tokenize(line).map((t) => t.text).join("")).toBe(line);
  });
  it("does not split names containing digits and survives unterminated quotes", () => {
    expect(kinds("t1 col2")).toEqual([]);
    expect(tokenize("'open").map((t) => t.text).join("")).toBe("'open");
    expect(tokenize('"open').map((t) => t.text).join("")).toBe('"open');
  });
});

describe("ddlHeader", () => {
  it("is one comment line whatever the names hold", () => {
    expect(ddlHeader("public", "customers", "09:05")).toBe("-- public.customers · generated today 09:05");
    for (const evil of ["a\nDROP TABLE x;--", "a\r\nDROP", "a\u2028DROP", "a\u0085DROP", "a\u0000b"]) {
      const h = ddlHeader("s", evil, "09:05");
      // eslint-disable-next-line no-control-regex -- the point of the test is that none of these survive
      expect(/[\n\r\u2028\u2029\u0085\u0000]/.test(h)).toBe(false);
      expect(h.startsWith("-- ")).toBe(true);
    }
  });
});

describe("tokenize types", () => {
  it("colours known types and called words, not plain names", () => {
    const k = (s: string) => tokenize(s).filter((t) => t.kind === "type").map((t) => t.text);
    expect(k("created_at timestamptz NOT NULL DEFAULT now(),")).toEqual(["timestamptz", "now"]);
    expect(k("email varchar(255)")).toEqual(["varchar"]);
    expect(k("name_text integer_x")).toEqual([]);
  });
});

describe("layoutDiagram", () => {
  const tables = [table("customers"), table("orders", [col("id", true), col("customer_id", false, true), col("note")]), table("lines", [col("order_id", false, true)]), table("tags")];
  const rels = [fk("orders", "customers", "customer_id"), fk("lines", "orders", "order_id")];
  const layout = layoutDiagram(tables, rels);
  const at = (n: string) => layout.cards.find((c) => c.name === n)!;

  it("puts parents left of children", () => {
    expect(at("customers").x).toBeLessThan(at("orders").x);
    expect(at("orders").x).toBeLessThan(at("lines").x);
    expect(at("tags").x).toBe(at("customers").x);
  });
  it("keeps a parent-only table next to its nearest child", () => {
    const l = layoutDiagram([table("a"), table("b"), table("c"), table("p")], [fk("b", "a"), fk("c", "b"), fk("c", "p")]);
    const x = (n: string) => l.cards.find((c) => c.name === n)!.x;
    expect(x("p")).toBe(x("b"));
    expect(x("a")).toBeLessThan(x("b"));
  });
  it("never overlaps cards in one column", () => {
    const col0 = layout.cards.filter((c) => c.x === at("customers").x).sort((a, b) => a.y - b.y);
    for (let i = 1; i < col0.length; i++) expect(col0[i].y).toBeGreaterThanOrEqual(col0[i - 1].y + col0[i - 1].h);
  });
  it("points edges at the right rows", () => {
    const e = layout.edges.find((x) => x.from === "orders")!;
    const o = at("orders");
    expect(o.rows[Math.round((e.fromY - o.y - 34 - 11) / 22)].name).toBe("customer_id");
    expect(layout.width).toBeGreaterThan(at("lines").x + at("lines").w);
  });
  it("orders keys first and tolerates cycles, self references and unknown tables", () => {
    expect(at("orders").rows.map((r) => r.name)).toEqual(["id", "customer_id", "note"]);
    const cyc = layoutDiagram([table("a"), table("b")], [fk("a", "b"), fk("b", "a"), fk("a", "a"), fk("a", "ghost")]);
    expect(cyc.cards).toHaveLength(2);
  });
  it("cuts long tables but keeps columns that edges attach to", () => {
    const wide = table("wide", Array.from({ length: 20 }, (_, i) => col(`c${i}`)));
    const l = layoutDiagram([wide, table("p")], [fk("wide", "p", "c19")]);
    const w = l.cards.find((c) => c.name === "wide")!;
    expect(w.rows.map((r) => r.name)).toContain("c19");
    expect(w.hidden).toBe(20 - w.rows.length);
  });
  it("marks unique columns", () => {
    const l = layoutDiagram([table("t", [col("id", true), col("email")])], [], { t: new Set(["email"]) });
    expect(l.cards[0].rows.map((r) => r.unique)).toEqual([false, true]);
  });
  it("handles no tables", () => {
    expect(layoutDiagram([], []).cards).toEqual([]);
  });
});

describe("edgePath", () => {
  const card = (x: number, y: number) => ({ name: "t", x, y, w: 240, h: 100, rows: [], hidden: 0, view: false });
  it("runs from the facing edges", () => {
    const a = card(0, 0), b = card(360, 0);
    expect(edgePath(b, a, 50, 20).d.startsWith("M360 50")).toBe(true);
    expect(edgePath(a, b, 20, 50).d.startsWith("M240 20")).toBe(true);
  });
  it("loops out and back for the same column and for self references", () => {
    const a = card(0, 0), b = card(0, 200);
    expect(edgePath(a, b, 20, 220).d).toContain("H276");
    expect(edgePath(a, a, 20, 40).d).toContain("v28");
  });
});

describe("flattenPlan", () => {
  const plan = node("Limit", { total_ms: 10, self_ms: 1, children: [node("Join", { total_ms: 9, self_ms: 2, children: [node("Seq Scan", { total_ms: 6, self_ms: 6 }), node("Index", { total_ms: 1, self_ms: 1 })] })] });
  it("lists nodes depth first with shares and one slow node", () => {
    const rows = flattenPlan(plan);
    expect(rows.map((r) => [r.node.label, r.depth])).toEqual([["Limit", 0], ["Join", 1], ["Seq Scan", 2], ["Index", 2]]);
    expect(rows.map((r) => r.slow)).toEqual([false, false, true, false]);
    expect(rows[2].share).toBeCloseTo(0.6);
  });
  it("hides the children of collapsed nodes", () => {
    expect(flattenPlan(plan, new Set(["0.0"])).map((r) => r.node.label)).toEqual(["Limit", "Join"]);
  });
  it("has no shares or slow flags for an untimed plan", () => {
    const rows = flattenPlan(node("Scan", { children: [node("Sub")] }));
    expect(rows.every((r) => r.share === null && !r.slow)).toBe(true);
    expect(flattenPlan(null)).toEqual([]);
  });
});

describe("missingIndexHint", () => {
  const scan = (filter: string, removed: string) =>
    node("Seq Scan", { detail: "on orders o", extra: [["Filter", filter], ["Rows removed by filter", removed]] });
  it("suggests the filtered columns when a scan discards many rows", () => {
    expect(missingIndexHint(scan("((customer_id = 5) AND (status = 'x'))", "1,204,866"))).toEqual({ table: "orders", columns: ["customer_id", "status"] });
  });
  it("stays quiet for small discards, index scans and nodes without a filter", () => {
    expect(missingIndexHint(scan("(a = 1)", "12"))).toBeNull();
    expect(missingIndexHint(node("Index Scan", { detail: "on orders", extra: [["Filter", "(a = 1)"], ["Rows removed by filter", "99999"]] }))).toBeNull();
    expect(missingIndexHint(node("Seq Scan", { detail: "on orders" }))).toBeNull();
  });
});

describe("diagram card width", () => {
  const col = (name: string, data_type: string) => ({ name, data_type, not_null: false, primary_key: false, foreign_key: false });

  it("grows so long names and types stay inside the box", () => {
    const t = { name: "t", kind: "table" as const, columns: [col("a_very_long_column_name_indeed", "character varying(255)")] };
    const w = layoutDiagram([t], []).cards[0].w;
    const { nameW, typeW } = columnWidths(t.columns);
    expect(w).toBeGreaterThanOrEqual(16 + nameW + typeW + 14.4); // room for the PK tag after the type
    expect(w).toBeGreaterThan(240);
  });

  it("keeps the standard width for short names and gives a long title room", () => {
    const short = { name: "t", kind: "table" as const, columns: [col("id", "int")] };
    expect(layoutDiagram([short], []).cards[0].w).toBe(240);
    const long = { name: "a_table_with_a_really_long_name_for_a_title", kind: "table" as const, columns: [col("id", "int")] };
    expect(layoutDiagram([long], []).cards[0].w).toBeGreaterThan(240);
  });

  it("starts the next column after the widest card, so wide cards do not overlap it", () => {
    const wide = { name: "wide", kind: "table" as const, columns: [col("x_long_column_name_here_please", "timestamp with time zone")] };
    const child = { name: "child", kind: "table" as const, columns: [col("wide_id", "int")] };
    const rel = [{ name: "fk", from_table: "child", from_columns: ["wide_id"], to_table: "wide", to_columns: ["x_long_column_name_here_please"] }];
    const { cards } = layoutDiagram([wide, child], rel as never);
    const w = cards.find((c) => c.name === "wide")!;
    const c = cards.find((c) => c.name === "child")!;
    expect(c.x).toBeGreaterThanOrEqual(w.x + w.w + 100);
  });
});

describe("edge routing", () => {
  const card = (name: string, x: number, y: number, w = 240, h = 100) => ({ name, x, y, w, h, rows: [], hidden: 0, view: false });

  it("keeps the direct path when nothing is in the way", () => {
    const a = card("a", 40, 40);
    const b = card("b", 400, 40);
    const r = edgeRoute(a, b, 60, 80, [a, b]);
    expect(r.points).toHaveLength(4);
  });

  it("goes around a card that sits between the two ends", () => {
    const a = card("a", 40, 40);
    const wall = card("wall", 400, 20, 240, 120); // straight in the way at y = 60
    const b = card("b", 760, 40);
    const r = edgeRoute(a, b, 60, 80, [a, wall, b]);
    expect(r.points!.length).toBeGreaterThan(4);
    // No horizontal piece of the route passes through the wall.
    const pts = r.points!;
    for (let i = 1; i < pts.length; i++) {
      if (pts[i].y !== pts[i - 1].y) continue;
      const lo = Math.min(pts[i].x, pts[i - 1].x);
      const hi = Math.max(pts[i].x, pts[i - 1].x);
      const crosses = lo < wall.x + wall.w && hi > wall.x && pts[i].y > wall.y && pts[i].y < wall.y + wall.h;
      expect(crosses).toBe(false);
    }
  });

  it("hops over a line that crosses it, and not over one that does not", () => {
    const line = [{ x: 0, y: 50 }, { x: 100, y: 50 }];
    const hop = pathThrough(line, [{ x: 50, y1: 0, y2: 100 }]);
    expect(hop).toContain("a5 5 0 0 1 10 0");
    expect(pathThrough(line, [{ x: 50, y1: 60, y2: 100 }])).toBe("M0 50 H100");
    // Leftwards, the arc turns the other way.
    expect(pathThrough([...line].reverse(), [{ x: 50, y1: 0, y2: 100 }])).toContain("a5 5 0 0 0 -10 0");
    // A crossing right at a corner is not hopped.
    expect(pathThrough(line, [{ x: 2, y1: 0, y2: 100 }])).toBe("M0 50 H100");
  });
});

describe("edge lanes", () => {
  const card = (name: string, x: number, y: number) => ({ name, x, y, w: 240, h: 100, rows: [], hidden: 0, view: false });

  it("gives lines into the same gutter different tracks", () => {
    const parent = card("p", 400, 40);
    const kids = [card("a", 40, 40), card("b", 40, 200), card("c", 40, 360)];
    const edges = kids.map((k, i) => ({ from: k.name, to: "p", fromY: k.y + 20, toY: 60 + i * 5, name: `fk${i}` }));
    const layout = { cards: [parent, ...kids], edges, width: 800, height: 600 };
    const verticals = routeAll(layout).map((r) => verticalSegments(r.points).map((v) => v.x));
    const innerTracks = verticals.map((v) => v[v.length - 1]);
    expect(new Set(innerTracks).size).toBe(3);
  });
});


describe("a dense schema", () => {
  it("never routes a line through a box that is not at either end", () => {
    let seed = 7;
    const rnd = () => ((seed = (seed * 1103515245 + 12345) & 0x7fffffff) / 0x7fffffff);
    const n = 45;
    const col = (name: string, pk = false) => ({ name: name + "x".repeat(Math.floor(rnd() * 14)), data_type: "varchar(255)", not_null: false, primary_key: pk, foreign_key: !pk });
    const tables = Array.from({ length: n }, (_, i) => ({
      name: `t${i}`,
      kind: "table" as const,
      columns: [{ ...col("id", true), name: "id" }, ...Array.from({ length: 3 + Math.floor(rnd() * 10) }, (_, j) => col(`c${j}`))],
    }));
    const rels = Array.from({ length: 70 }, (_, i) => {
      const a = Math.floor(rnd() * n);
      let b = Math.floor(rnd() * n);
      if (b === a) b = (a + 1) % n;
      return { name: `fk${i}`, from_table: `t${a}`, from_columns: ["c0"], to_table: `t${b}`, to_columns: ["id"] };
    });
    const layout = layoutDiagram(tables, rels as never);
    let through = 0;
    routeAll(layout).forEach((r, id) => {
      const e = layout.edges[id];
      const p = r.points ?? [];
      for (let i = 1; i < p.length; i++) {
        const [A, B] = [p[i - 1], p[i]];
        for (const c of layout.cards) {
          if (c.name === e.from || c.name === e.to) continue;
          const inX = Math.min(A.x, B.x) < c.x + c.w && Math.max(A.x, B.x) > c.x;
          const inY = Math.min(A.y, B.y) < c.y + c.h && Math.max(A.y, B.y) > c.y;
          if (A.y === B.y && A.y > c.y && A.y < c.y + c.h && inX) through++;
          if (A.x === B.x && A.x > c.x && A.x < c.x + c.w && inY) through++;
        }
      }
    });
    expect(through).toBe(0);
  });
});

describe("flameBlocks", () => {
  const node = (label: string, total: number | null, children: PlanNode[] = [], self: number | null = null): PlanNode => ({
    label,
    detail: null,
    est_rows: null,
    actual_rows: null,
    self_ms: self,
    total_ms: total,
    loops: null,
    extra: [],
    children,
  });

  it("draws nothing without timings", () => {
    expect(flameBlocks(null)).toEqual([]);
    expect(flameBlocks(node("Seq Scan", null))).toEqual([]);
    expect(flameBlocks(node("Seq Scan", 0))).toEqual([]);
  });

  it("makes the root fill the width", () => {
    const [root] = flameBlocks(node("Sort", 100));
    expect(root).toMatchObject({ path: "0", depth: 0, x: 0, w: 1, ms: 100 });
  });

  it("puts children side by side under their parent, each as wide as its share of the root", () => {
    const blocks = flameBlocks(node("Hash Join", 100, [node("Seq Scan a", 60), node("Seq Scan b", 30)]));
    const a = blocks.find((b) => b.path === "0.0")!;
    const b = blocks.find((b) => b.path === "0.1")!;
    expect(a).toMatchObject({ depth: 1, x: 0, w: 0.6 });
    expect(b.depth).toBe(1);
    expect(b.x).toBeCloseTo(0.6);
    expect(b.w).toBeCloseTo(0.3);
  });

  it("keeps children inside the parent when loops make their times add up to more", () => {
    const blocks = flameBlocks(node("Nested Loop", 100, [node("Index Scan", 90), node("Index Scan", 90)]));
    const kids = blocks.filter((b) => b.depth === 1);
    expect(kids.reduce((s, k) => s + k.w, 0)).toBeCloseTo(1);
    expect(kids[1].x + kids[1].w).toBeLessThanOrEqual(1 + 1e-9);
  });

  it("skips a child that has no time, and what is below it", () => {
    const blocks = flameBlocks(node("Append", 50, [node("Result", null, [node("Seq Scan", 10)]), node("Seq Scan", 20)]));
    expect(blocks.map((b) => b.path)).toEqual(["0", "0.1"]);
  });

  it("uses the same paths as the tree, so a selection means the same node", () => {
    const plan = node("A", 10, [node("B", 6, [node("C", 3)]), node("D", 2)]);
    expect(flameBlocks(plan).map((b) => b.path).sort()).toEqual(flattenPlan(plan).map((r) => r.path).sort());
  });
});

describe("moveCards", () => {
  const cols = (names: string[]) => names.map((n, i) => ({ name: n, data_type: "int", nullable: false, primary_key: i === 0, foreign_key: false, default: null, auto_increment: false, comment: null, unique: false }));
  const card = (name: string, x: number, y: number) => ({ name, x, y, w: 240, h: 100, rows: cols(["id"]) as never, hidden: 0, view: false });
  const base = (): Layout => ({
    cards: [card("orders", 40, 40), card("users", 400, 40)],
    edges: [{ from: "orders", to: "users", fromY: 80, toY: 95, name: "fk" }],
    width: 700,
    height: 320,
  });

  it("returns the same layout when nothing moved", () => {
    const l = base();
    expect(moveCards(l, {})).toBe(l);
  });

  it("moves a card and shifts only its own end of each line", () => {
    const moved = moveCards(base(), { users: { x: 500, y: 140 } });
    expect(moved.cards.find((c) => c.name === "users")).toMatchObject({ x: 500, y: 140 });
    expect(moved.cards.find((c) => c.name === "orders")).toMatchObject({ x: 40, y: 40 });
    expect(moved.edges[0]).toMatchObject({ fromY: 80, toY: 195 });
  });

  it("shifts both ends of a line that points at its own table", () => {
    const l = base();
    l.edges = [{ from: "users", to: "users", fromY: 70, toY: 90, name: "parent" }];
    expect(moveCards(l, { users: { x: 400, y: 100 } }).edges[0]).toMatchObject({ fromY: 130, toY: 150 });
  });

  it("never lets a card go above or left of the canvas", () => {
    const moved = moveCards(base(), { orders: { x: -50, y: -9 } });
    expect(moved.cards[0]).toMatchObject({ x: 0, y: 0 });
  });

  it("grows the canvas to hold a card dragged past the edge", () => {
    const moved = moveCards(base(), { users: { x: 900, y: 600 } });
    expect(moved.width).toBeGreaterThanOrEqual(900 + 240);
    expect(moved.height).toBeGreaterThanOrEqual(600 + 100);
  });

  it("ignores a name that is not a card", () => {
    const l = base();
    expect(moveCards(l, { ghost: { x: 1, y: 1 } }).cards).toEqual(l.cards);
  });
});

describe("sanitizePositions", () => {
  it("keeps good positions for known tables, rounded", () => {
    expect(sanitizePositions({ users: { x: 10.4, y: 20.6 } }, ["users"])).toEqual({ users: { x: 10, y: 21 } });
  });
  it("drops unknown tables, bad numbers and non-objects", () => {
    const raw = { gone: { x: 1, y: 1 }, a: { x: "1", y: 2 }, b: { x: NaN, y: 2 }, c: null, d: 5, ok: { x: 1, y: 2 } };
    expect(sanitizePositions(raw, ["a", "b", "c", "d", "ok"])).toEqual({ ok: { x: 1, y: 2 } });
  });
  it("clamps wild values and survives nonsense", () => {
    expect(sanitizePositions({ a: { x: -5, y: 9e9 } }, ["a"])).toEqual({ a: { x: 0, y: 20000 } });
    expect(sanitizePositions("nope", ["a"])).toEqual({});
    expect(sanitizePositions(null, ["a"])).toEqual({});
  });
});
