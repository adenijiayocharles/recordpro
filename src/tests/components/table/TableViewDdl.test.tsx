// @vitest-environment jsdom
import { cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";

vi.mock("@tauri-apps/plugin-dialog", () => ({ save: vi.fn(() => Promise.resolve("/x/t.sql")) }));
vi.mock("@/lib/api", async (original) => ({
  ...(await original<typeof import("@/lib/api")>()),
  api: { tableDdl: vi.fn(() => Promise.resolve("CREATE TABLE t ();")), saveText: vi.fn(() => Promise.reject({ code: "io", message: "The disk is full" })) },
}));
import { TableView } from "@/components/table/TableView";

afterEach(cleanup);

const conn = { id: "c", config: { driver: "sqlite", advanced: { read_only: false } }, schema: { schemas: [] } } as never;

describe("saving DDL", () => {
  it("says on the DDL view why it could not", async () => {
    render(<TableView conn={conn} schema="main" table={{ name: "t", kind: "table", columns: [] }} active view="ddl" onView={() => {}} onStatus={() => {}} onOpenInEditor={() => {}} onSchemaChanged={() => {}} externalReload={0} onOpenReference={() => {}} />);
    const button = screen.getByRole("button", { name: "Save as .sql" });
    await waitFor(() => expect(button.hasAttribute("disabled")).toBe(false));
    fireEvent.click(button);
    expect(await screen.findByText(/The disk is full/)).toBeTruthy();
  });
});
