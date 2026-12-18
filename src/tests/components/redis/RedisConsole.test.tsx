// @vitest-environment jsdom
import { cleanup, render, screen, waitFor } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { Conn } from "@/lib/types";

const redisCommand = vi.fn();
vi.mock("@/lib/api", async () => {
  const actual = await vi.importActual<typeof import("@/lib/api")>("@/lib/api");
  return { ...actual, api: { redisCommand: (...a: unknown[]) => redisCommand(...a) } };
});
import { RedisConsole } from "@/components/redis/RedisConsole";

const conn = { id: "r1", config: { host: "localhost", port: 6379 } } as unknown as Conn;
beforeEach(() => {
  redisCommand.mockReset();
  // jsdom has no element scrolling; the real webview does.
  Element.prototype.scrollTo = () => undefined;
});
afterEach(cleanup);

const box = () => screen.getByPlaceholderText("Type a command") as HTMLInputElement;

describe("RedisConsole", () => {
  it("prints the reply under the command and does not report a change for a read", async () => {
    redisCommand.mockResolvedValue({ text: "PONG", changed: false, confirm: null });
    const onChanged = vi.fn();
    render(<RedisConsole conn={conn} db={0} onChanged={onChanged} />);
    await userEvent.type(box(), "PING{Enter}");
    await waitFor(() => expect(screen.getByText("PONG")).toBeTruthy());
    expect(redisCommand).toHaveBeenCalledWith("r1", 0, "PING", false);
    expect(onChanged).not.toHaveBeenCalled();
    expect(screen.getAllByText(/localhost:6379>/).length).toBeGreaterThan(0);
  });
  it("tells the parent when a command changed data", async () => {
    redisCommand.mockResolvedValue({ text: "OK", changed: true, confirm: null });
    const onChanged = vi.fn();
    render(<RedisConsole conn={conn} db={2} onChanged={onChanged} />);
    await userEvent.type(box(), "SET a 1{Enter}");
    await waitFor(() => expect(onChanged).toHaveBeenCalledTimes(1));
    expect(screen.getAllByText(/localhost:6379\[2\]>/).length).toBeGreaterThan(0);
  });
  it("recalls earlier commands with the arrow keys and clears with clear", async () => {
    redisCommand.mockResolvedValue({ text: "x", changed: false, confirm: null });
    render(<RedisConsole conn={conn} db={0} onChanged={() => undefined} />);
    await userEvent.type(box(), "GET a{Enter}");
    await waitFor(() => expect(redisCommand).toHaveBeenCalledTimes(1));
    await userEvent.type(box(), "{ArrowUp}");
    expect(box().value).toBe("GET a");
    await userEvent.clear(box());
    await userEvent.type(box(), "clear{Enter}");
    expect(redisCommand).toHaveBeenCalledTimes(1);
    expect(screen.queryByText("x")).toBeNull();
  });
  it("asks before a destructive command and runs it only on yes", async () => {
    redisCommand.mockResolvedValueOnce({ text: "", changed: false, confirm: "FLUSHDB deletes every key" });
    redisCommand.mockResolvedValueOnce({ text: "OK", changed: true, confirm: null });
    const onChanged = vi.fn();
    render(<RedisConsole conn={conn} db={0} onChanged={onChanged} />);
    await userEvent.type(box(), "FLUSHDB{Enter}");
    await waitFor(() => expect(screen.getByText("Run this command?")).toBeTruthy());
    expect(onChanged).not.toHaveBeenCalled();
    await userEvent.click(screen.getByRole("button", { name: "Run" }));
    await waitFor(() => expect(redisCommand).toHaveBeenLastCalledWith("r1", 0, "FLUSHDB", true));
    await waitFor(() => expect(onChanged).toHaveBeenCalledTimes(1));
  });
  it("records a cancelled destructive command without running it", async () => {
    redisCommand.mockResolvedValueOnce({ text: "", changed: false, confirm: "FLUSHDB deletes every key" });
    render(<RedisConsole conn={conn} db={0} onChanged={() => undefined} />);
    await userEvent.type(box(), "FLUSHDB{Enter}");
    await waitFor(() => expect(screen.getByText("Run this command?")).toBeTruthy());
    await userEvent.click(screen.getByRole("button", { name: "Cancel" }));
    expect(redisCommand).toHaveBeenCalledTimes(1);
    expect(screen.getByText("Cancelled")).toBeTruthy();
  });
});
