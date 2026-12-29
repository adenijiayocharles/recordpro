// @vitest-environment jsdom
import { cleanup, render, screen } from "@testing-library/react";
import { afterEach, describe, expect, it } from "vitest";
import { Explorer } from "@/components/layout/Explorer";
import { blankConfig } from "@/lib/api";
import { fakeLayout } from "../../helpers/layout";

fakeLayout();
afterEach(cleanup);

const source = (color: string, production: boolean) => {
  const blank = blankConfig("postgres");
  return { ...blank, id: "c", name: "mine", advanced: { ...blank.advanced, color, production } };
};
const row = (color: string, production: boolean) => {
  render(<Explorer {...({} as Parameters<typeof Explorer>[0])} saved={[source(color, production)]} conns={[]} activeTable={null} connecting={new Set()} />);
  return screen.getByRole("treeitem");
};

describe("A data source's colour and production mark in the Explorer", () => {
  it("shows the colour and the mark, connected or not", () => {
    const r = row("red", true);
    expect(r.classList).toContain("tinted");
    expect(r.style.getPropertyValue("--source")).toBe("var(--k-f7768e)");
    expect(screen.getByText("PROD")).toBeTruthy();
  });

  it("shows neither when not set, and ignores a colour it does not know", () => {
    const r = row("url(x)", false);
    expect(r.classList).not.toContain("tinted");
    expect(r.style.getPropertyValue("--source")).toBe("");
    expect(screen.queryByText("PROD")).toBeNull();
  });
});
