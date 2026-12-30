// @vitest-environment jsdom
import { cleanup, render } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";

type Handler = (e: { payload: string }) => void;
let handler: Handler | null = null;
const unlisten = vi.fn();
vi.mock("@tauri-apps/api/event", () => ({
  listen: vi.fn((_name: string, h: Handler) => {
    handler = h;
    return Promise.resolve(unlisten);
  }),
}));
import { useAppMenu, type MenuActions } from "@/lib/hooks/useAppMenu";

function Page({ actions }: { actions: MenuActions }) {
  useAppMenu(actions);
  return null;
}
const actions = (): MenuActions => ({ "new-source": vi.fn(), "open-file": vi.fn(), import: vi.fn(), settings: vi.fn(), update: vi.fn(), "close-tab": vi.fn(), "zoom-in": vi.fn(), "zoom-out": vi.fn(), "zoom-reset": vi.fn() });
const flush = () => new Promise((r) => setTimeout(r, 0));

afterEach(() => {
  cleanup();
  handler = null;
  unlisten.mockClear();
});

describe("useAppMenu", () => {
  it("runs the action named by the menu click, and ignores an id it does not know", async () => {
    const a = actions();
    render(<Page actions={a} />);
    await flush();
    handler?.({ payload: "new-source" });
    handler?.({ payload: "close-tab" });
    handler?.({ payload: "nonsense" });
    handler?.({ payload: "toString" });
    expect(a["new-source"]).toHaveBeenCalledTimes(1);
    expect(a["close-tab"]).toHaveBeenCalledTimes(1);
    expect(a.settings).not.toHaveBeenCalled();
  });

  it("calls the newest handlers after a re-render", async () => {
    const first = actions();
    const { rerender } = render(<Page actions={first} />);
    await flush();
    const second = actions();
    rerender(<Page actions={second} />);
    handler?.({ payload: "open-file" });
    expect(first["open-file"]).not.toHaveBeenCalled();
    expect(second["open-file"]).toHaveBeenCalledTimes(1);
  });

  it("stops listening when the page goes", async () => {
    const { unmount } = render(<Page actions={actions()} />);
    await flush();
    unmount();
    expect(unlisten).toHaveBeenCalledTimes(1);
  });
});
