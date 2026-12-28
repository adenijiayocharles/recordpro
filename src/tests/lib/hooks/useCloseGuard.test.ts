// @vitest-environment jsdom
import { renderHook } from "@testing-library/react";
import { describe, expect, it, vi } from "vitest";

type Handler = (e: { preventDefault: () => void }) => void;
const win = vi.hoisted(() => ({ handler: null as unknown, destroy: vi.fn(() => Promise.resolve()), unlisten: vi.fn() }));
vi.mock("@tauri-apps/api/window", () => ({
  getCurrentWindow: () => ({ onCloseRequested: (h: unknown) => ((win.handler = h), Promise.resolve(win.unlisten)), destroy: win.destroy }),
}));
import { useCloseGuard } from "@/lib/hooks/useCloseGuard";

describe("closing the window", () => {
  it("goes ahead when nothing would be lost, and asks first when something would", () => {
    let dirty = false;
    let yes: (() => void) | null = null;
    renderHook(() => useCloseGuard(() => dirty, (close) => (yes = close)));
    const preventDefault = vi.fn();
    (win.handler as Handler)({ preventDefault });
    expect(preventDefault).not.toHaveBeenCalled();
    dirty = true;
    (win.handler as Handler)({ preventDefault });
    expect(preventDefault).toHaveBeenCalledOnce();
    expect(win.destroy).not.toHaveBeenCalled();
    yes!();
    expect(win.destroy).toHaveBeenCalledOnce();
  });
});
