// @vitest-environment jsdom
import { act, cleanup, fireEvent, render, screen } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";

const api = vi.hoisted(() => ({ compareTables: vi.fn() }));
vi.mock("@/lib/api", async (original) => ({ ...(await original<typeof import("@/lib/api")>()), api }));
import { CompareView } from "@/components/schema/CompareView";

afterEach(cleanup);

const columns = [{ name: "id", data_type: "int", primary_key: true }];
const conn = { id: "c", config: { driver: "sqlite", name: "s" }, schema: { schemas: [{ name: "main", tables: ["a", "b", "z"].map((name) => ({ name, kind: "table", columns })) }] } } as never;
const script = { text: "INSERT INTO b VALUES (1);", statements: 1 };
const answer = { columns: ["id"], left_only_columns: [], right_only_columns: [], left_rows: 7, right_rows: 9, identical: 6, changed: 0, only_left: 1, only_right: 0, rows: [], shown: 0, left_to_right: script, right_to_left: script, elapsed_ms: 1 };

describe("data compare", () => {
  it("drops the answer for tables that are no longer chosen", async () => {
    let finish!: (v: unknown) => void;
    api.compareTables.mockReturnValueOnce(new Promise((r) => (finish = r)));
    render(<CompareView conns={[conn]} active onStatus={() => {}} onOpenInEditor={() => {}} />);
    fireEvent.click(screen.getByRole("button", { name: /^Compare$/ }));
    fireEvent.change(screen.getByLabelText("Right table"), { target: { value: "z" } });
    await act(async () => finish(answer));
    expect(screen.queryByText("9 rows")).toBeNull();
    expect(screen.getByRole("button", { name: /^Compare$/ }).hasAttribute("disabled")).toBe(false);
  });
});
