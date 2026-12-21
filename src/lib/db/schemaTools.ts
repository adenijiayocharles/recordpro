import type { ColumnInfo, ForeignKey, PlanNode, TableInfo } from "@/lib/api";

/**
 * The `-- schema.table · generated today HH:MM` line. Names are database
 * content and may hold a newline, which would end the comment and leave the
 * rest of the name as live SQL once the text is copied or opened in an editor.
 * Every control and line-separator character becomes a space.
 */
export function ddlHeader(schema: string, table: string, clock: string): string {
  // Control characters are exactly what this strips, so the pattern names them on purpose.
  // eslint-disable-next-line no-control-regex
  const safe = (s: string) => s.replace(/[\u0000-\u001f\u007f-\u009f\u2028\u2029]/g, " ");
  return `-- ${safe(schema)}.${safe(table)} · generated today ${clock}`;
}

export function countNodes(node: PlanNode | null): number {
  return node ? 1 + node.children.reduce((n, c) => n + countNodes(c), 0) : 0;
}

/** 1,536 B → "1.5 KB". Sizes in the structure view are estimates, so one decimal is plenty. */
export function formatBytes(n: number | null | undefined): string {
  if (n == null) return "—";
  if (n < 1024) return `${n} B`;
  const units = ["kB", "MB", "GB", "TB"];
  let v = n / 1024;
  let i = 0;
  while (v >= 1024 && i < units.length - 1) {
    v /= 1024;
    i++;
  }
  return `${v >= 100 ? Math.round(v) : v.toFixed(1)} ${units[i]}`;
}

export function formatMs(ms: number | null | undefined): string {
  if (ms == null) return "—";
  if (ms < 1) return `${ms.toFixed(2)} ms`;
  if (ms < 1000) return `${ms.toFixed(1)} ms`;
  return `${(ms / 1000).toFixed(2)} s`;
}

// ---- DDL highlighting ----

export type TokenKind = "kw" | "str" | "num" | "ident" | "comment" | "type" | "plain";
export interface Token {
  text: string;
  kind: TokenKind;
}

const KEYWORDS = new Set(
  (
    "ALTER TABLE ADD COLUMN CREATE INDEX UNIQUE VIEW MATERIALIZED AS ON USING PRIMARY KEY FOREIGN REFERENCES CONSTRAINT CHECK DEFAULT NOT NULL " +
    "GENERATED ALWAYS BY IDENTITY STORED COMMENT IS IF EXISTS CASCADE RESTRICT SET NO ACTION DELETE UPDATE AND OR IN SELECT FROM WHERE JOIN " +
    "DROP CONCURRENTLY AUTO_INCREMENT ENGINE CHARSET COLLATE ROWID WITHOUT TEMPORARY TEMP VIRTUAL"
  ).split(" "),
);

const TYPES = new Set(
  "bigint int integer smallint tinyint mediumint text varchar char character numeric decimal real double float boolean bool date time timestamp timestamptz interval json jsonb uuid bytea blob serial bigserial smallserial money varying".split(" "),
);

/** Splits one line of SQL for colouring. Not a parser: only to tell keywords, strings and names apart. */
export function tokenize(line: string): Token[] {
  const out: Token[] = [];
  const push = (text: string, kind: TokenKind) => {
    const last = out[out.length - 1];
    if (last && last.kind === kind && kind === "plain") last.text += text;
    else out.push({ text, kind });
  };
  let i = 0;
  while (i < line.length) {
    const c = line[i];
    if (c === "-" && line[i + 1] === "-") {
      push(line.slice(i), "comment");
      break;
    }
    if (c === "'") {
      let j = i + 1;
      while (j < line.length) {
        if (line[j] === "'" && line[j + 1] === "'") j += 2;
        else if (line[j] === "'") break;
        else j++;
      }
      push(line.slice(i, j + 1), "str");
      i = j + 1;
    } else if (c === '"' || c === "`") {
      const j = line.indexOf(c, i + 1);
      const end = j === -1 ? line.length : j + 1;
      push(line.slice(i, end), "ident");
      i = end;
    } else if (/[0-9]/.test(c) && !/[A-Za-z0-9_$]/.test(line[i - 1] ?? " ")) {
      const m = /^[0-9]+(\.[0-9]+)?/.exec(line.slice(i))!;
      push(m[0], "num");
      i += m[0].length;
    } else if (/[A-Za-z_]/.test(c)) {
      const m = /^[A-Za-z_][A-Za-z0-9_$]*/.exec(line.slice(i))!;
      const word = m[0];
      const upper = word.toUpperCase();
      // A word that is not a keyword is a type or a function when it is a known type or is called: varchar(255), now().
      const isType = !KEYWORDS.has(upper) && (TYPES.has(word.toLowerCase()) || line[i + word.length] === "(");
      push(word, KEYWORDS.has(upper) ? "kw" : isType ? "type" : "plain");
      i += word.length;
    } else {
      push(c, "plain");
      i++;
    }
  }
  return out;
}

// ---- schema diagram ----

export const CARD_W = 240;
export const CARD_HEAD = 34;
export const ROW_H = 22;
const GAP_X = 120;
/** Width of one 12px monospace character. */
export const CH = 7.2;

/** The two text columns of a card: where the data type starts, and where the key tag starts after it. */
export function columnWidths(rows: { name: string; data_type: string }[]): { nameW: number; typeW: number } {
  return {
    nameW: Math.max(...rows.map((r) => r.name.length), 4) * CH + 16,
    typeW: Math.max(...rows.map((r) => r.data_type.length), 4) * CH + 16,
  };
}

/** A card is as wide as its longest line: title, or name + type + key tag. Never narrower than CARD_W. */
export function cardWidth(title: string, rows: { name: string; data_type: string }[]): number {
  const { nameW, typeW } = columnWidths(rows);
  const body = 16 + nameW + typeW + 2 * CH + 16; // the PK / FK / UQ tag fits after the type
  const head = 16 + title.length * 7.8 + 16; // 13px bold monospace
  return Math.ceil(Math.max(CARD_W, body, head));
}
const GAP_Y = 48;
const MAX_ROWS = 12;

export interface Card {
  name: string;
  x: number;
  y: number;
  w: number;
  h: number;
  /** Columns drawn: keys first, then the rest, cut at MAX_ROWS. */
  rows: (ColumnInfo & { unique: boolean })[];
  hidden: number;
  view: boolean;
}

export interface Edge {
  from: string;
  to: string;
  /** y of the foreign-key column row on the child card, and of the parent's key row. */
  fromY: number;
  toY: number;
  name: string;
}

export interface Layout {
  cards: Card[];
  edges: Edge[];
  width: number;
  height: number;
}

/**
 * Tables with no outgoing foreign key go in the first column, and each table
 * sits one column to the right of the furthest table it points at, so
 * arrows mostly run one way. Cycles and self references are ignored for placement.
 */
export function layoutDiagram(tables: TableInfo[], relations: ForeignKey[], uniques: Record<string, Set<string>> = {}): Layout {
  const names = new Set(tables.map((t) => t.name));
  const rels = relations.filter((r) => names.has(r.from_table) && names.has(r.to_table) && r.from_table !== r.to_table);

  const depth = new Map<string, number>();
  const visiting = new Set<string>();
  const depthOf = (n: string): number => {
    const known = depth.get(n);
    if (known !== undefined) return known;
    if (visiting.has(n)) return 0; // cycle
    visiting.add(n);
    const d = rels.filter((r) => r.from_table === n).reduce((m, r) => Math.max(m, depthOf(r.to_table) + 1), 0);
    visiting.delete(n);
    depth.set(n, d);
    return d;
  };
  tables.forEach((t) => depthOf(t.name));
  // A table that only others point at sits just left of its nearest child, so its arrows stay short.
  for (const t of tables) {
    if (rels.some((r) => r.from_table === t.name)) continue;
    const kids = rels.filter((r) => r.to_table === t.name).map((r) => depth.get(r.from_table) ?? 0);
    if (kids.length) depth.set(t.name, Math.max(0, Math.min(...kids) - 1));
  }

  const columns: TableInfo[][] = [];
  for (const t of [...tables].sort((a, b) => a.name.localeCompare(b.name))) {
    (columns[depth.get(t.name)!] ??= []).push(t);
  }

  const cards: Card[] = [];
  let width = 0;
  let height = 0;
  let colX = 40;
  columns.forEach((col) => {
    if (!col) return;
    let y = 40;
    let colW = CARD_W;
    for (const t of col) {
      const ordered = [...t.columns].sort((a, b) => Number(b.primary_key) - Number(a.primary_key) || Number(b.foreign_key) - Number(a.foreign_key));
      // Keep every column an edge attaches to, whatever the cut.
      const needed = new Set(relations.filter((r) => r.from_table === t.name).flatMap((r) => r.from_columns).concat(relations.filter((r) => r.to_table === t.name).flatMap((r) => r.to_columns)));
      const shown = ordered.filter((c, i) => i < MAX_ROWS || needed.has(c.name));
      const h = CARD_HEAD + shown.length * ROW_H + 12;
      const w = cardWidth(t.kind === "view" ? `${t.name} (view)` : t.name, shown);
      colW = Math.max(colW, w);
      cards.push({
        name: t.name,
        x: colX,
        y,
        w,
        h,
        rows: shown.map((c) => ({ ...c, unique: !!uniques[t.name]?.has(c.name) })),
        hidden: t.columns.length - shown.length,
        view: t.kind === "view",
      });
      y += h + GAP_Y;
    }
    // Cards in a column share its left edge; the next column starts after the widest.
    width = Math.max(width, colX + colW + 40);
    colX += colW + GAP_X;
    height = Math.max(height, y);
  });

  const byName = new Map(cards.map((c) => [c.name, c]));
  const rowY = (card: Card, col: string | undefined) => {
    const i = Math.max(0, card.rows.findIndex((r) => r.name === col));
    return card.y + CARD_HEAD + i * ROW_H + ROW_H / 2;
  };
  const edges: Edge[] = [];
  for (const r of relations) {
    const a = byName.get(r.from_table);
    const b = byName.get(r.to_table);
    if (!a || !b) continue;
    edges.push({ from: a.name, to: b.name, fromY: rowY(a, r.from_columns[0]), toY: rowY(b, r.to_columns[0]), name: r.name });
  }
  return { cards, edges, width: Math.max(width, 480), height: Math.max(height, 320) };
}

/** Where the user put cards by hand, by table name. Cards not listed stay where the layout placed them. */
export type Positions = Record<string, { x: number; y: number }>;

const MAX_POS = 20000;
const clampPos = (n: number) => Math.min(MAX_POS, Math.max(0, Math.round(n)));

/** Keep only a sane position for each table that still exists, so an old or hand-edited file cannot break the diagram. */
export function sanitizePositions(raw: unknown, tableNames: string[]): Positions {
  const out: Positions = {};
  if (!raw || typeof raw !== "object") return out;
  const known = new Set(tableNames);
  for (const [name, v] of Object.entries(raw as Record<string, unknown>)) {
    if (!known.has(name) || !v || typeof v !== "object") continue;
    const { x, y } = v as { x?: unknown; y?: unknown };
    if (typeof x !== "number" || typeof y !== "number" || !Number.isFinite(x) || !Number.isFinite(y)) continue;
    out[name] = { x: clampPos(x), y: clampPos(y) };
  }
  return out;
}

/**
 * The layout with some cards moved by hand. A line's ends sit on a row of its card, so they move with it, and the
 * canvas grows to hold a card dragged past the edge. With nothing moved the same layout comes back.
 */
export function moveCards(layout: Layout, moved: Positions): Layout {
  const mine = layout.cards.filter((c) => moved[c.name]);
  if (!mine.length) return layout;
  const delta = new Map<string, number>();
  const cards = layout.cards.map((c) => {
    const p = moved[c.name];
    if (!p) return c;
    const x = clampPos(p.x);
    const y = clampPos(p.y);
    delta.set(c.name, y - c.y);
    return { ...c, x, y };
  });
  const edges = layout.edges.map((e) => ({ ...e, fromY: e.fromY + (delta.get(e.from) ?? 0), toY: e.toY + (delta.get(e.to) ?? 0) }));
  const width = Math.max(480, ...cards.map((c) => c.x + c.w + 40));
  const height = Math.max(320, ...cards.map((c) => c.y + c.h + 40));
  return { cards, edges, width: Math.max(width, layout.width), height: Math.max(height, layout.height) };
}

const LANE_STEP = 6;

/** Hands out 0, 1, 2… per (kind, position), so lines that would share a track get neighbouring ones. */
export class Lanes {
  private used_ = new Map<string, number>();
  used(kind: string, at: number): number {
    return this.used_.get(`${kind}:${Math.round(at)}`) ?? 0;
  }
  next(kind: string, at: number): number {
    const key = `${kind}:${Math.round(at)}`;
    const n = this.used_.get(key) ?? 0;
    this.used_.set(key, n + 1);
    return n;
  }
}

/** Routes for every edge, sharing one set of lanes so they spread out. */
export function routeAll(layout: Layout): Route[] {
  const byName = new Map(layout.cards.map((c) => [c.name, c]));
  const lanes = new Lanes();
  return layout.edges.map((e) => edgeRoute(byName.get(e.from)!, byName.get(e.to)!, e.fromY, e.toY, layout.cards, lanes));
}

export interface Pt {
  x: number;
  y: number;
}

export interface Route {
  /** Corner points of an orthogonal line, or `null` for a self-reference (drawn from `loop`). */
  points: Pt[] | null;
  loop?: string;
  lx: number;
  ly: number;
}

/** Right edge of the widest card in this card's column: where its gutter really starts. */
function columnRight(card: Card, cards: Card[]): number {
  return Math.max(card.x + card.w, ...cards.filter((c) => c.x === card.x).map((c) => c.x + c.w));
}

/** Does a horizontal line at `y` between `xa` and `xb` pass through this card (with a little air)? */
function blocks(c: Card, xa: number, xb: number, y: number): boolean {
  const lo = Math.min(xa, xb);
  const hi = Math.max(xa, xb);
  return c.x - 4 < hi && c.x + c.w + 4 > lo && y > c.y - 6 && y < c.y + c.h + 6;
}

/**
 * The corner points of a line from one card to the other. It leaves the right
 * or left edge, turns in the gutter beside the parent, and, when the straight
 * run would go through other cards, drops into the nearest free gap between
 * cards and runs along that instead.
 */
export function edgeRoute(from: Card, to: Card, fromY: number, toY: number, cards: Card[] = [], lanes: Lanes = new Lanes()): Route {
  if (from === to) {
    const x = from.x + from.w;
    return { points: null, loop: `M${x} ${fromY} h28 v28 h-28`, lx: x + 34, ly: fromY + 14 };
  }
  const toRight = to.x >= from.x + from.w;
  const toLeft = to.x + to.w <= from.x;
  let x1: number, x2: number;
  if (toRight) {
    x1 = from.x + from.w;
    x2 = to.x;
  } else if (toLeft) {
    x1 = from.x;
    x2 = to.x + to.w;
  } else {
    // Same column: leave on the right and come back in on the right.
    x1 = from.x + from.w;
    x2 = to.x + to.w;
    const edge = columnRight(from, cards);
    const bulge = edge + 36 + lanes.next("bulge", edge) * LANE_STEP;
    return { points: [{ x: x1, y: fromY }, { x: bulge, y: fromY }, { x: bulge, y: toY }, { x: x2, y: toY }], lx: bulge + 6, ly: (fromY + toY) / 2 };
  }
  // Turn in the gutter beside the parent, so a long edge does not run down the middle of other cards.
  // Each line gets its own track in the gutter, so lines side by side do not lie on top of each other.
  const near = Math.abs(x2 - x1) <= 2 * 36 + 8;
  // Beside a parent on the left, the gutter starts after the widest box of its column, not after the parent.
  const inEdge = toRight ? x2 : columnRight(to, cards);
  const slot = near ? 0 : lanes.next("in", inEdge);
  const mid = near ? (x1 + x2) / 2 : toRight ? inEdge - 28 - slot * LANE_STEP : inEdge + 28 + slot * LANE_STEP;
  const direct: Pt[] = [{ x: x1, y: fromY }, { x: mid, y: fromY }, { x: mid, y: toY }, { x: x2, y: toY }];
  const label = { lx: mid + 4, ly: (fromY + toY) / 2 - 4 };

  const others = cards.filter((c) => c !== from && c !== to);
  if (!others.some((c) => blocks(c, x1, mid, fromY))) return { points: direct, ...label };

  // Free lanes sit in the gaps between cards (and above the first). A gap only
  // holds so many tracks 6 px apart; when one is full the line takes the next nearest.
  const candidates = [{ y: 20, cap: 3 }, ...others.flatMap((c) => [c.y - GAP_Y / 2, c.y + c.h + GAP_Y / 2].map((y) => ({ y, cap: 7 })))]
    // On a 6 px grid, so gaps at nearly the same height share one set of tracks.
    .map(({ y, cap }) => ({ y: Math.round(y / 6) * 6, cap }))
    .filter(({ y }) => y > 6 && !others.some((c) => blocks(c, x1, mid, y)))
    .filter(({ y, cap }) => lanes.used("lane", y) < cap)
    .sort((p, q) => Math.abs(p.y - fromY) + Math.abs(p.y - toY) - (Math.abs(q.y - fromY) + Math.abs(q.y - toY)));
  if (!candidates.length) return { points: direct, ...label };
  const gap = candidates[0].y;
  // Tracks in a gap: the middle, then just below and above it in turn.
  const k = lanes.next("lane", gap);
  const lane = gap + (k % 2 ? 1 : -1) * Math.ceil(k / 2) * 6;
  const outEdge = toRight ? columnRight(from, cards) : from.x;
  const out = outEdge + (toRight ? 14 : -14) + (toRight ? 1 : -1) * lanes.next("out", outEdge) * LANE_STEP;
  return {
    points: [{ x: x1, y: fromY }, { x: out, y: fromY }, { x: out, y: lane }, { x: mid, y: lane }, { x: mid, y: toY }, { x: x2, y: toY }],
    lx: mid + 4,
    ly: (lane + toY) / 2 - 4,
  };
}

/** The vertical pieces of a route, for other lines to hop over. */
export function verticalSegments(points: Pt[] | null): { x: number; y1: number; y2: number }[] {
  if (!points) return [];
  const out: { x: number; y1: number; y2: number }[] = [];
  for (let i = 1; i < points.length; i++) {
    const a = points[i - 1];
    const b = points[i];
    if (a.x === b.x && a.y !== b.y) out.push({ x: a.x, y1: Math.min(a.y, b.y), y2: Math.max(a.y, b.y) });
  }
  return out;
}

const HOP = 5;

/**
 * An SVG path through the points. Where a horizontal piece crosses one of the
 * `over` vertical pieces of another line, it makes a small arc over it, so
 * crossing lines read as crossing and not as joined.
 */
export function pathThrough(points: Pt[], over: { x: number; y1: number; y2: number }[] = []): string {
  let d = `M${points[0].x} ${points[0].y}`;
  for (let i = 1; i < points.length; i++) {
    const a = points[i - 1];
    const b = points[i];
    if (a.y !== b.y) {
      d += ` V${b.y}`;
      continue;
    }
    const dir = Math.sign(b.x - a.x);
    const crossings = over
      .filter((v) => v.y1 < a.y && v.y2 > a.y && (v.x - a.x) * dir > HOP + 1 && (b.x - v.x) * dir > HOP + 1)
      .map((v) => v.x)
      .sort((p, q) => (p - q) * dir);
    for (const x of crossings) d += ` H${x - dir * HOP} a${HOP} ${HOP} 0 0 ${dir > 0 ? 1 : 0} ${dir * 2 * HOP} 0`;
    d += ` H${b.x}`;
  }
  return d;
}

/** An SVG path from the right or left edge of one card to the near edge of the other. */
export function edgePath(from: Card, to: Card, fromY: number, toY: number, cards: Card[] = []): { d: string; lx: number; ly: number } {
  const r = edgeRoute(from, to, fromY, toY, cards);
  return { d: r.points ? pathThrough(r.points) : r.loop!, lx: r.lx, ly: r.ly };
}

// ---- explain plan ----

export interface PlanRow {
  node: PlanNode;
  depth: number;
  path: string;
  /** Share of the slowest path's time, 0–1, when the plan was timed. */
  share: number | null;
  slow: boolean;
  /** Last child of its parent, for the └ / ├ glyph. */
  last: boolean;
}

/** Depth-first rows for the tree table. `slow` marks the node with the most own time when it is over a fifth of the total. */
export function flattenPlan(root: PlanNode | null, collapsed: Set<string> = new Set()): PlanRow[] {
  if (!root) return [];
  const total = root.total_ms ?? null;
  const all: PlanRow[] = [];
  const walk = (node: PlanNode, depth: number, path: string, last: boolean) => {
    all.push({ node, depth, path, share: total && node.self_ms != null ? node.self_ms / total : null, slow: false, last });
    if (!collapsed.has(path)) node.children.forEach((c, i) => walk(c, depth + 1, `${path}.${i}`, i === node.children.length - 1));
  };
  walk(root, 0, "0", true);
  const timed = all.filter((r) => r.share != null);
  if (timed.length) {
    const worst = timed.reduce((a, b) => (b.share! > a.share! ? b : a));
    if (worst.share! >= 0.2) worst.slow = true;
  }
  return all;
}

/** A Seq Scan with a filter that threw most rows away is the usual place for a missing index. */
export function missingIndexHint(node: PlanNode): { table: string; columns: string[] } | null {
  if (!/seq scan|table scan|^SCAN$/i.test(node.label)) return null;
  const filter = node.extra.find(([k]) => k === "Filter")?.[1];
  const removed = Number(node.extra.find(([k]) => k === "Rows removed by filter")?.[1].replace(/,/g, ""));
  const table = /on (\w+)/.exec(node.detail ?? "")?.[1];
  if (!filter || !table || !(removed > 1000)) return null;
  const columns = [...new Set([...filter.matchAll(/\(?"?([a-z_][a-z0-9_]*)"?\s*(?:=|>=|<=|>|<|~~|IN\b)/gi)].map((m) => m[1].toLowerCase()))];
  return columns.length ? { table, columns } : null;
}

// ---- flame graph ----

export interface FlameBlock {
  node: PlanNode;
  /** Same path as `flattenPlan` gives the node, so a selection means the same node in both views. */
  path: string;
  depth: number;
  /** Left edge and width as fractions (0–1) of the root's width. */
  x: number;
  w: number;
  ms: number;
}

/**
 * Blocks for an icicle-style flame graph: the root fills the width and each node's width is its share of the
 * root's time. Children sit side by side inside their parent. When loops or parallel workers make children add
 * up to more than their parent, they are scaled down to fit. A node with no time is left out, with what is below it.
 */
export function flameBlocks(root: PlanNode | null): FlameBlock[] {
  const total = root?.total_ms ?? 0;
  if (!root || !(total > 0)) return [];
  const out: FlameBlock[] = [];
  const place = (node: PlanNode, path: string, depth: number, x: number, w: number) => {
    out.push({ node, path, depth, x, w, ms: node.total_ms ?? 0 });
    const kids = node.children.map((c, i) => ({ c, i })).filter(({ c }) => (c.total_ms ?? 0) > 0);
    const want = kids.reduce((s, { c }) => s + c.total_ms! / total, 0);
    const scale = want > w ? w / want : 1;
    let at = x;
    for (const { c, i } of kids) {
      const cw = (c.total_ms! / total) * scale;
      place(c, `${path}.${i}`, depth + 1, at, cw);
      at += cw;
    }
  };
  place(root, "0", 0, 0, 1);
  return out;
}
