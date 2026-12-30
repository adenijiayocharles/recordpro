// @vitest-environment jsdom
import { cleanup, render, screen } from "@testing-library/react";
import { afterEach, describe, expect, it } from "vitest";
import { Explorer } from "@/components/layout/Explorer";
import { blankConfig } from "@/lib/api";
import { fakeLayout } from "../../helpers/layout";

fakeLayout();
afterEach(cleanup);

describe("Databases and schemas in the Explorer", () => {
  it("are alphabetical whatever their case, with MySQL's own last", () => {
    const config = { ...blankConfig("mysql"), id: "c", name: "mine" };
    // As the server sorts them: capitals first.
    const names = ["Zeta", "apple", "shop10", "shop2", "mysql"];
    const conn = { id: "c", config, version: "8", schema: { database: "", schemas: names.map((name) => ({ name, tables: [] })) } };
    const props = { saved: [config], conns: [conn], activeTable: null, connecting: new Set() };
    render(<Explorer {...(props as unknown as Parameters<typeof Explorer>[0])} />);
    const shown = screen.getAllByRole("treeitem").map((r) => r.querySelector(".ellipsis")?.textContent);
    expect(shown.filter((n) => names.includes(n ?? ""))).toEqual(["apple", "shop2", "shop10", "Zeta", "mysql"]);
  });
});
