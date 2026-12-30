// @vitest-environment jsdom
import { cleanup, fireEvent, render, screen } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import { StructureView } from "@/components/table/StructureView";

const column = (name: string, primary_key = false) => ({ name, data_type: "text", primary_key, nullable: !primary_key, default: null, generated: null, comment: null, keys: [] });
const detail = {
  object: "table",
  columns: [column("id", true), column("note")],
  indexes: [],
  foreign_keys: [],
  referenced_by: [],
  checks: [],
  stats: { rows_estimate: null, total_bytes: null, owner: null, last_analyzed: null, comment: null },
} as never;
const table = "t";
const show = (onAction: (() => void) | null) => render(<StructureView table={table} detail={detail} error={null} pending={[]} pendingSql={[]} pendingProblem={null} onDiscard={() => {}} onAction={onAction} canChangeType />);

afterEach(cleanup);

describe("table structure", () => {
  it("asks for the change on the column whose button was pressed", () => {
    const act = vi.fn();
    show(act);
    fireEvent.click(screen.getAllByRole("button", { name: "Drop" })[1]);
    expect(act).toHaveBeenCalledWith({ kind: "drop_column", column: "note" });
  });

  it("offers no changes when none can be made", () => {
    show(null);
    for (const name of ["Drop", "Rename", "Type"]) expect(screen.queryByRole("button", { name })).toBeNull();
  });
});
