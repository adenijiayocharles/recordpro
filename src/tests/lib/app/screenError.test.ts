import { beforeEach, describe, expect, it, vi } from "vitest";

const api = vi.hoisted(() => ({ logScreenError: vi.fn(() => Promise.resolve()) }));
vi.mock("@/lib/api", () => ({ api }));
import { logScreenError } from "@/lib/app/screenError";

beforeEach(() => api.logScreenError.mockClear());

describe("noting a screen error", () => {
  it("sends the kind and the place, never the message", () => {
    const error = new TypeError("no row for bob@example.com");
    error.stack = "TypeError: no row for bob@example.com\n    at draw (tauri://localhost/assets/index-abc.js:40:1234)";
    logScreenError("draw", error);
    expect(api.logScreenError).toHaveBeenCalledWith("draw", "TypeError", "index-abc.js:40:1234");
  });

  it("reads the place from the app window's own stacks", () => {
    const error = new Error("boom");
    error.stack = "draw@tauri://localhost/assets/index-abc.js:7:9\nrender@tauri://localhost/assets/index-abc.js:8:1";
    logScreenError("draw", error);
    expect(api.logScreenError).toHaveBeenCalledWith("draw", "Error", "index-abc.js:7:9");
  });

  it("uses the backend's code for a rejected command", () => {
    logScreenError("promise", { code: "session_lost", message: "secret details" });
    expect(api.logScreenError).toHaveBeenCalledWith("promise", "session_lost", "");
  });

  it("does not take a place from the message", () => {
    const error = new Error("bad value at x.js:1:2");
    error.stack = "Error: bad value at x.js:1:2";
    logScreenError("event", error);
    expect(api.logScreenError).toHaveBeenCalledWith("event", "Error", "");
  });
});
