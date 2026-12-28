// @vitest-environment jsdom
import { act, cleanup, fireEvent, render, screen } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

const api = vi.hoisted(() => ({ redisScan: vi.fn(), redisMemory: vi.fn(), redisKey: vi.fn(), redisDelete: vi.fn(), redisTtl: vi.fn() }));
vi.mock("@/lib/api", async (original) => ({ ...(await original<typeof import("@/lib/api")>()), api }));
import { RedisView } from "@/components/redis/RedisView";

const source = (readOnly = false) => ({ id: "c", config: { driver: "redis", advanced: { read_only: readOnly } } }) as never;
const click = (el: Element) => act(async () => void fireEvent.click(el));
const button = (name: string) => screen.getByRole("button", { name }) as HTMLButtonElement;
const openKey = async (readOnly = false) => {
  render(<RedisView conn={source(readOnly)} db={0} pattern="*" active onStatus={() => {}} />);
  await act(async () => {});
  await click(screen.getByRole("option", { name: /session:1/ }));
};

beforeEach(() => {
  Element.prototype.scrollTo = () => {}; // jsdom has no scrolling
  api.redisScan.mockResolvedValue({ keys: [{ name: "session:1", kind: "string", ttl_ms: -1 }], cursor: "0", db_size: 1, skipped: 0 });
  api.redisMemory.mockResolvedValue("1M");
  api.redisKey.mockResolvedValue({ name: "session:1", kind: "string", ttl_ms: -1, size: 5, encoding: "raw", length: 5, value: { shape: "text", text: "hello", binary: false, truncated: false } });
  api.redisDelete.mockResolvedValue(undefined);
  api.redisTtl.mockResolvedValue(undefined);
});
afterEach(() => {
  cleanup();
  vi.clearAllMocks();
});

describe("a Redis key", () => {
  it("asks before deleting it", async () => {
    await openKey();
    await click(button("Delete"));
    expect(api.redisDelete).not.toHaveBeenCalled();
    const confirm = screen.getAllByRole("button", { name: "Delete" });
    await click(confirm[confirm.length - 1]);
    expect(api.redisDelete).toHaveBeenCalledWith("c", 0, "session:1");
  });

  it("refuses an expiry that is not whole seconds", async () => {
    await openKey();
    await click(button("Expiry"));
    fireEvent.change(screen.getByLabelText(/Expires in/), { target: { value: "1.5" } });
    await click(button("Save"));
    expect(api.redisTtl).not.toHaveBeenCalled();
    expect(screen.getByRole("alert").textContent).toContain("whole seconds");
  });

  it("cannot be changed on a read-only source", async () => {
    await openKey(true);
    for (const name of ["Edit value", "Expiry", "Rename", "Delete"]) expect(button(name).disabled, name).toBe(true);
  });
});
