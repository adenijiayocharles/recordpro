// @vitest-environment jsdom
import { act, cleanup, fireEvent, render, screen } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

const api = vi.hoisted(() => ({ mongoFind: vi.fn(), mongoAggregate: vi.fn(), mongoDelete: vi.fn(), cancelPage: vi.fn(() => Promise.resolve()) }));
vi.mock("@/lib/api", async (original) => ({ ...(await original<typeof import("@/lib/api")>()), api }));
import { CollectionView } from "@/components/mongo/CollectionView";

const found = { documents: [{ _id: { $numberInt: "1" }, name: "ada" }], matched: 1, truncated: false, elapsed_ms: 3 };
const source = (readOnly = false) => ({ id: "c", config: { driver: "mongodb", advanced: { read_only: readOnly } } }) as never;
const show = async (readOnly = false) => {
  const view = render(<CollectionView conn={source(readOnly)} database="shop" collection="users" active onStatus={() => {}} />);
  await act(async () => {});
  return view;
};
const press = (name: string) => act(async () => void fireEvent.click(screen.getByRole("button", { name })));

beforeEach(() => {
  api.mongoFind.mockResolvedValue(found);
  api.mongoDelete.mockResolvedValue(undefined);
});
afterEach(() => {
  cleanup();
  vi.clearAllMocks();
});

describe("a MongoDB collection", () => {
  it("stops the query that is running, and only offers that while one is", async () => {
    await show();
    expect(screen.queryByRole("button", { name: "Stop" })).toBeNull();
    api.mongoFind.mockReturnValue(new Promise(() => {}));
    await press("Find");
    const job = api.mongoFind.mock.calls[api.mongoFind.mock.calls.length - 1][2];
    await press("Stop");
    expect(api.cancelPage).toHaveBeenCalledWith(job);
  });

  it("ends a query nobody is waiting for any more", async () => {
    api.mongoFind.mockReturnValue(new Promise(() => {}));
    const view = await show();
    const job = api.mongoFind.mock.calls[0][2];
    view.unmount();
    expect(api.cancelPage).toHaveBeenCalledWith(job);
  });

  it("asks before deleting a document", async () => {
    await show();
    await press("Delete");
    expect(api.mongoDelete).not.toHaveBeenCalled();
    await press("Delete document");
    expect(api.mongoDelete).toHaveBeenCalledWith("c", "shop", "users", expect.stringContaining("1"));
  });

  it("offers no changes on a read-only source", async () => {
    await show(true);
    for (const name of ["Insert document", "Edit", "Delete"]) expect((screen.getByRole("button", { name }) as HTMLButtonElement).disabled).toBe(true);
  });
});
