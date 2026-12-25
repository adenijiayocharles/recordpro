// @vitest-environment jsdom
import { cleanup, render, screen, waitFor } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

const mocks = vi.hoisted(() => ({ previewNewSchema: vi.fn(), createSchema: vi.fn(), listCharsets: vi.fn() }));
vi.mock("@/lib/api", async () => {
  const actual = await vi.importActual<typeof import("@/lib/api")>("@/lib/api");
  return { ...actual, api: mocks };
});
import { NewSchemaDialog } from "@/components/dialogs/NewSchemaDialog";
import type { Conn } from "@/lib/types";

const charsets = [
  { name: "latin1", default_collation: "latin1_swedish_ci", collations: ["latin1_bin", "latin1_swedish_ci"] },
  { name: "utf8mb4", default_collation: "utf8mb4_0900_ai_ci", collations: ["utf8mb4_0900_ai_ci"] },
];
beforeEach(() => {
  mocks.previewNewSchema.mockReset().mockResolvedValue([{ sql: "CREATE" }]);
  mocks.createSchema.mockReset().mockResolvedValue({ statements: [], committed: true });
  mocks.listCharsets.mockReset().mockResolvedValue(charsets);
});
afterEach(cleanup);

const setup = (driver: string) =>
  render(<NewSchemaDialog conn={{ id: "c1", config: { driver, name: "src" } } as unknown as Conn} onClose={() => undefined} onCreated={() => undefined} />);
const set = () => screen.getByLabelText("Character set") as HTMLSelectElement;
const collation = () => screen.getByLabelText("Collation") as HTMLSelectElement;
const create = (noun: string) => screen.getByRole("button", { name: `Create ${noun}` }) as HTMLButtonElement;

describe("NewSchemaDialog", () => {
  it("sends the chosen character set and collation on MySQL", async () => {
    setup("mysql");
    await screen.findByRole("option", { name: "latin1" });
    expect(collation().disabled).toBe(true);
    await userEvent.type(screen.getByLabelText("Database name"), "audit");
    await userEvent.selectOptions(set(), "latin1");
    await userEvent.selectOptions(collation(), "latin1_bin");
    await waitFor(() => expect(create("database").disabled).toBe(false));
    await userEvent.click(create("database"));
    expect(mocks.createSchema).toHaveBeenCalledWith("c1", "audit", { charset: "latin1", collation: "latin1_bin" });
  });

  it("forgets the collation when the character set changes", async () => {
    setup("mysql");
    await screen.findByRole("option", { name: "latin1" });
    await userEvent.selectOptions(set(), "latin1");
    await userEvent.selectOptions(collation(), "latin1_bin");
    await userEvent.selectOptions(set(), "utf8mb4");
    expect(collation().value).toBe("");
  });

  it("has no encoding lists on PostgreSQL", async () => {
    setup("postgres");
    expect(screen.queryByLabelText("Character set")).toBeNull();
    await userEvent.type(screen.getByLabelText("Schema name"), "audit");
    await waitFor(() => expect(create("schema").disabled).toBe(false));
    await userEvent.click(create("schema"));
    expect(mocks.createSchema).toHaveBeenCalledWith("c1", "audit", { charset: null, collation: null });
    expect(mocks.listCharsets).not.toHaveBeenCalled();
  });
});
