import { beforeEach, describe, expect, it, vi } from "vitest";

const invoke = vi.hoisted(() => vi.fn(async (_command: string, _args?: Record<string, unknown>) => undefined));
vi.mock("@tauri-apps/api/core", () => ({ invoke, Channel: class {} }));

import { api } from "@/lib/api";
import { markProduction, setProductionAsker } from "@/lib/app/production";

/** Every call that changes a data source, with made-up arguments. */
const writes: Array<[string, (id: string) => Promise<unknown>]> = [
  ["apply_changes", (id) => api.applyChanges(id, "s", "t", [], true, false)],
  ["create_table", (id) => api.createTable(id, "s", {} as never)],
  ["create_view", (id) => api.createView(id, "s", {} as never)],
  ["create_schema", (id) => api.createSchema(id, "n", {} as never)],
  ["drop_schema", (id) => api.dropSchema(id, "n", false)],
  ["apply_edits", (id) => api.applyEdits(id, "s", "t", [], true)],
  ["import_apply", (id) => api.importApply(id, "s", "t", "/p.csv", null, [], {} as never, true)],
  ["mongo_insert", (id) => api.mongoInsert(id, "d", "c", "{}")],
  ["mongo_replace", (id) => api.mongoReplace(id, "d", "c", "1", "{}")],
  ["mongo_delete", (id) => api.mongoDelete(id, "d", "c", "1")],
  ["mongo_create_index", (id) => api.mongoCreateIndex(id, {} as never)],
  ["mongo_drop_index", (id) => api.mongoDropIndex(id, "d", "c", "n")],
  ["redis_edit", (id) => api.redisEdit(id, 0, "k", {} as never)],
  ["redis_rename", (id) => api.redisRename(id, 0, "k", "n")],
  ["redis_delete", (id) => api.redisDelete(id, 0, "k")],
  ["redis_ttl", (id) => api.redisTtl(id, 0, "k", null)],
];

beforeEach(() => {
  invoke.mockClear();
  markProduction("prod", true);
  markProduction("dev", false);
  setProductionAsker(async () => true);
});

describe("writes tell the backend whether the person said yes", () => {
  it.each(writes)("%s", async (command, call) => {
    await call("prod");
    expect(invoke).toHaveBeenLastCalledWith(command, expect.objectContaining({ confirmed: true }));
    await call("dev");
    expect(invoke).toHaveBeenLastCalledWith(command, expect.objectContaining({ confirmed: false }));
  });
});
