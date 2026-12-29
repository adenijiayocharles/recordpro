// @vitest-environment jsdom
import { cleanup, render, screen } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { Explorer } from "@/components/layout/Explorer";
import { api } from "@/lib/api";
import type { Conn } from "@/lib/types";
import { fakeLayout } from "../../helpers/layout";

fakeLayout();
afterEach(cleanup);

const read = { name: "mysql", tables: [{ name: "user", kind: "table" as const, columns: [] }] };
const own = { name: "mysql", tables: [] };
const conn = {
  id: "c",
  sample: false,
  version: "1",
  config: { id: "c", name: "my source", driver: "mysql", database: "", host: "h", port: 1, user: "u", advanced: { read_only: false } },
  schema: { version: "1", database: "", schemas: [{ name: "shop", tables: [] }, own] },
} as unknown as Conn;

const show = () => {
  const onSchemaLoaded = vi.fn();
  render(<Explorer {...({ onSchemaLoaded } as unknown as Parameters<typeof Explorer>[0])} saved={[conn.config]} conns={[conn]} activeTable={null} connecting={new Set()} />);
  return onSchemaLoaded;
};
const toggle = () => userEvent.click(screen.getByRole("treeitem", { name: /^mysql/ }));

describe("A MySQL system database in the Explorer", () => {
  let load: ReturnType<typeof vi.spyOn>;
  beforeEach(() => {
    load = vi.spyOn(api, "systemSchema").mockResolvedValue(read);
  });
  afterEach(() => load.mockRestore());

  it("is not read until it is opened, then only once", async () => {
    const onSchemaLoaded = show();
    expect(load).not.toHaveBeenCalled();
    await toggle();
    await toggle();
    await toggle();
    expect(load).toHaveBeenCalledTimes(1);
    expect(load).toHaveBeenCalledWith("c", "mysql");
    expect(onSchemaLoaded).toHaveBeenCalledWith("c", own, read);
  });

  it("says why it could not be read", async () => {
    load.mockRejectedValue({ code: "database", message: "access denied" });
    show();
    await toggle();
    expect(await screen.findByText("access denied")).toBeTruthy();
  });
});
