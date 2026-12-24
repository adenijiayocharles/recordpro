import { afterEach, describe, expect, it, vi } from "vitest";

vi.mock("@tauri-apps/api/core", () => ({ invoke: vi.fn() }));
import { api, type Change } from "@/lib/api";
import { markProduction, setProductionAsker } from "@/lib/app/production";

afterEach(() => setProductionAsker(null));

const asked = async (changes: Change[]) => {
  let what = "";
  markProduction("p", true);
  setProductionAsker(async (w) => {
    what = w;
    return true;
  });
  await api.applyChanges("p", "public", "orders", changes, true, true);
  return what;
};

describe("what the production prompt says", () => {
  it("names the table action", async () => {
    expect(await asked([{ kind: "rename_table", to: "o" }])).toBe("rename orders");
    expect(await asked([{ kind: "truncate_table" }])).toBe("delete every row of orders");
    expect(await asked([{ kind: "drop_table" }])).toBe("drop orders");
  });
  it("keeps the general wording for other changes", async () => {
    expect(await asked([{ kind: "drop_column", name: "a" }])).toBe("change the structure of orders");
  });
});
