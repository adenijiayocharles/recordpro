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
    fireEvent.change(screen.getByLabelText("B table"), { target: { value: "z" } });
    await act(async () => finish(answer));
    expect(screen.queryByText("9 rows")).toBeNull();
    expect(screen.getByRole("button", { name: /^Compare$/ }).hasAttribute("disabled")).toBe(false);
  });
});

const row = (kind: string, id: string) => ({ kind, key: [id], left: kind === "only_right" ? null : [id], right: kind === "only_left" ? null : [id], differs: [false] });
const found = { ...answer, changed: 1, only_left: 1, only_right: 1, shown: 3, rows: [row("changed", "11"), row("only_left", "22"), row("only_right", "33")], left_to_right: { text: "-- change b", statements: 1 }, right_to_left: { text: "-- change a", statements: 1 } };
const compared = async (result: unknown = found) => {
  api.compareTables.mockResolvedValueOnce(result);
  render(<CompareView conns={[conn]} active onStatus={() => {}} onOpenInEditor={() => {}} />);
  await act(async () => fireEvent.click(screen.getByRole("button", { name: /^Compare$/ })));
};
const press = (name: RegExp | string) => fireEvent.click(screen.getByRole("button", { name }));

describe("data compare results", () => {
  it("shows one kind of difference at a time", async () => {
    await compared();
    expect(screen.queryByText("22")).toBeTruthy();
    press(/^Only in B/);
    expect(screen.queryByText("22")).toBeNull();
    expect(screen.queryByText("33")).toBeTruthy();
    press(/^All differences/);
    expect(screen.queryByText("11")).toBeTruthy();
  });

  it("says so when none of a kind were among the rows sent", async () => {
    await compared({ ...found, changed: 4, rows: [row("only_left", "22")], shown: 1 });
    press(/^Changed/);
    expect(screen.getByText(/among the differences shown/)).toBeTruthy();
  });

  it("names which table the script changes", async () => {
    await compared();
    expect(screen.getByLabelText("Sync script").textContent).toContain("-- change b");
    expect(screen.getByText("Changes s · main.b")).toBeTruthy();
    press("Make A match B");
    expect(screen.getByLabelText("Sync script").textContent).toContain("-- change a");
    expect(screen.getByText("Changes s · main.a")).toBeTruthy();
  });

  it("picks the columns to match on from a list that closes again", async () => {
    await compared();
    const picker = () => screen.getByRole("button", { name: /Match rows on/ });
    expect(screen.queryByRole("checkbox")).toBeNull();
    fireEvent.click(picker());
    fireEvent.click(screen.getByRole("checkbox", { name: /id/ }));
    // Nothing to match on, so there is nothing to compare.
    expect(screen.getByRole("button", { name: /^Compare/ }).hasAttribute("disabled")).toBe(true);
    fireEvent.keyDown(picker(), { key: "Escape" });
    expect(screen.queryByRole("checkbox")).toBeNull();
  });
});
