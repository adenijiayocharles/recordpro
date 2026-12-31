// @vitest-environment jsdom
import { cleanup, render, screen } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";

vi.mock("@/lib/api", async () => {
  const actual = await vi.importActual<typeof import("@/lib/api")>("@/lib/api");
  const entry = { id: 1, ts_ms: 0, connection: "shop", connection_id: "s", database: "main", sql: "SELECT 1", status: "ok", duration_ms: 1, rows: 1, message: null };
  return {
    ...actual,
    api: {
      historyList: vi.fn(() => Promise.resolve([{ ...entry, client: "claude-code\u202e" }, { ...entry, id: 2, client: null }])),
      historySetAside: vi.fn(() => Promise.resolve(null)),
    },
  };
});
import { HistoryView } from "@/components/console/HistoryView";

afterEach(cleanup);

describe("History of AI queries", () => {
  it("names the assistant that ran a statement, and only there", async () => {
    render(<HistoryView conns={[]} saved={[]} active onOpen={() => undefined} />);
    await screen.findAllByRole("option");
    const [theirs, mine] = screen.getAllByRole("option");
    expect(theirs.textContent).toContain("via claude-code\\u{202e}");
    expect(mine.textContent).not.toContain("via");
  });
});
