// @vitest-environment jsdom
import { cleanup, fireEvent, render, screen } from "@testing-library/react";
import { afterEach, describe, expect, it } from "vitest";
import { ReviewChangesDialog, type ReviewSource } from "@/components/dialogs/ReviewChangesDialog";

afterEach(cleanup);

type C = { name: string };
const changes: C[] = [{ name: "a" }, { name: "b" }];
const source: ReviewSource<C> = {
  noun: "change",
  preview: (items) => Promise.resolve(items.map((c, i) => ({ sql: `DROP ${c.name}`, change: i, destructive: true, no_transaction: false, label: "DROP" }))),
  apply: () => new Promise(() => {}),
  summarize: (c) => c.name,
  badge: () => ({ text: "DROP", tone: "red" }),
};

describe("the destructive-change tick", () => {
  it("is cleared when the chosen changes change", async () => {
    render(<ReviewChangesDialog conn={{ id: "c", config: { driver: "sqlite", name: "s" } } as never} subject="t" changes={changes} source={source} onBack={() => {}} onApplied={() => {}} />);
    const tick = () => screen.getByRole("checkbox", { name: /Confirm \d destructive/ }) as HTMLInputElement;
    await screen.findByText(/Confirm 2 destructive/);
    fireEvent.click(screen.getByRole("checkbox", { name: "Include change 2: b" }));
    await screen.findByText(/Confirm 1 destructive/);
    fireEvent.click(tick());
    fireEvent.click(screen.getByRole("checkbox", { name: "Include change 2: b" }));
    await screen.findByText(/Confirm 2 destructive/);
    expect(tick().checked).toBe(false);
  });
});
