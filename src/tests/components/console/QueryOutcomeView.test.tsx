// @vitest-environment jsdom
import { cleanup, render, screen } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, describe, expect, it, vi } from "vitest";
import type { ColumnInfo, QueryResult } from "@/lib/api";
import type { Outcome } from "@/lib/db/queryOutcome";
import { QueryOutcomeView } from "@/components/console/QueryOutcomeView";

// The grid is virtualized and measures its box, which jsdom cannot; it has its own tests.
vi.mock("@/components/table/DataGrid", () => ({ DataGrid: ({ rows }: { rows: unknown[] }) => <div data-testid="grid">{rows.length} rows</div> }));

afterEach(cleanup);

const result = (over: Partial<QueryResult>): QueryResult => ({ columns: [], rows: [], affected: null, truncated: false, pageable: false, ...over }) as QueryResult;
const col = { name: "id", data_type: "INTEGER" } as ColumnInfo;
const view = (outcome: Outcome, onStop: (() => void) | null = null) =>
  render(<QueryOutcomeView outcome={outcome} columns={[col]} runKey="⌘↵" onStop={onStop} selected={null} onSelect={() => undefined} />);

describe("QueryOutcomeView", () => {
  it("says how to run before anything has", () => {
    view({ kind: "none" });
    expect(screen.getByText(/Press ⌘↵ to run/)).toBeTruthy();
  });
  it("offers Stop only when the run can be cancelled", async () => {
    const stop = vi.fn();
    const { unmount } = view({ kind: "running" }, stop);
    await userEvent.click(screen.getByRole("button", { name: "Stop" }));
    expect(stop).toHaveBeenCalledTimes(1);
    unmount();
    view({ kind: "running" });
    expect(screen.queryByRole("button", { name: "Stop" })).toBeNull();
  });
  it("shows an error with its hint and code", () => {
    view({ kind: "error", at: 1, error: { message: "syntax error", hint: "check the comma", code: "42601" } as never });
    expect(screen.getByRole("alert").textContent).toContain("syntax error");
    expect(screen.getByText("check the comma")).toBeTruthy();
    expect(screen.getByText("Code 42601")).toBeTruthy();
  });
  it("reports rows affected, or just that a statement ran", () => {
    const { unmount } = view({ kind: "ok", at: 1, sql: "", from: 0, skip: 0, result: result({ affected: 1 }) });
    expect(screen.getByRole("status").textContent).toContain("1 row affected");
    unmount();
    view({ kind: "ok", at: 1, sql: "", from: 0, skip: 0, result: result({ affected: 1200 }) });
    expect(screen.getByRole("status").textContent).toContain("1,200 rows affected");
  });
  it("shows the grid, says when nothing matched, and warns about a cut-off result", () => {
    const { unmount } = view({ kind: "ok", at: 1, sql: "", from: 0, skip: 0, result: result({ columns: [col], rows: [] }) });
    expect(screen.getByText("No rows matched.")).toBeTruthy();
    unmount();
    view({ kind: "ok", at: 1, sql: "", from: 0, skip: 0, result: result({ columns: [col], rows: [[1], [2]], truncated: true }) });
    expect(screen.getByTestId("grid").textContent).toBe("2 rows");
    expect(screen.getByText(/Showing the first 2 rows/)).toBeTruthy();
  });
});
