// @vitest-environment jsdom
import { act, cleanup, fireEvent, render, screen } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

const api = vi.hoisted(() => ({ importInspect: vi.fn(), importSample: vi.fn(), importApply: vi.fn() }));
vi.mock("@/lib/api", async (original) => ({ ...(await original<typeof import("@/lib/api")>()), api }));
vi.mock("@tauri-apps/plugin-dialog", () => ({ open: vi.fn() }));
import { ImportDialog } from "@/components/dialogs/ImportDialog";

const column = (name: string) => ({ name, data_type: "text", primary_key: false, nullable: true });
const conn = { id: "c", config: { driver: "sqlite" }, schema: { schemas: [{ name: "main", tables: [{ name: "people", kind: "table", columns: [column("name")] }] }] } } as never;
const press = (name: string) => act(async () => void fireEvent.click(screen.getByRole("button", { name })));
const imported = vi.fn();

const toReview = async () => {
  render(<ImportDialog conn={conn} schema="main" table="people" onClose={() => {}} onImported={imported} />);
  fireEvent.change(screen.getByLabelText(/CSV file/), { target: { value: "/tmp/people.csv" } });
  await press("Next: match columns");
  await press("Next: review");
};

beforeEach(() => {
  api.importInspect.mockResolvedValue({ headers: ["name"], sample: [["ada"]], total_rows: 1, delimiter: ",", encoding: "UTF-8", guesses: [{ kind: "none" }] });
  api.importSample.mockResolvedValue({ rows: 1, problems: [], statements: [{ sql: "INSERT INTO people (name) VALUES ('ada')" }] });
});
afterEach(() => {
  cleanup();
  vi.clearAllMocks();
});

describe("importing a file", () => {
  it("writes nothing until the last step's button is pressed", async () => {
    api.importApply.mockResolvedValue({ committed: true, rolled_back: false, statements: [{ error: null }] });
    await toReview();
    expect(api.importApply).not.toHaveBeenCalled();
    await press("Import 1 row");
    expect(api.importApply).toHaveBeenCalledOnce();
    expect(imported).toHaveBeenCalled();
    expect(screen.getByRole("status").textContent).toContain("Imported 1 row");
  });

  it("says which row failed and that nothing went in", async () => {
    api.importApply.mockResolvedValue({ committed: false, rolled_back: true, statements: [{ error: "too long" }] });
    await toReview();
    await press("Import 1 row");
    expect(screen.getByRole("alert").textContent).toBe("Row 1 failed: too long. Nothing was imported.");
    expect(imported).not.toHaveBeenCalled();
  });

  it("will not import rows that have problems", async () => {
    api.importSample.mockResolvedValue({ rows: 1, problems: ["Row 1: not a number"], statements: [] });
    await toReview();
    expect((screen.getByRole("button", { name: "Import 1 row" }) as HTMLButtonElement).disabled).toBe(true);
  });
});
