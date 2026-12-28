// @vitest-environment jsdom
import { act, cleanup, fireEvent, render, screen } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";

const api = vi.hoisted(() => ({ runQuery: vi.fn(), explainQuery: vi.fn(), checkSql: vi.fn(() => Promise.resolve([])), consoleTxn: vi.fn(() => Promise.resolve()), cancelQuery: vi.fn(() => Promise.resolve()) }));
vi.mock("@/lib/api", async (original) => ({ ...(await original<typeof import("@/lib/api")>()), api }));
import { ConsoleView } from "@/components/console/ConsoleView";
import { getSettings, saveSettings } from "@/lib/app/settings";

vi.stubGlobal("ResizeObserver", class { observe() {} unobserve() {} disconnect() {} });
// CodeMirror measures text, which jsdom cannot.
Range.prototype.getClientRects = () => [] as unknown as DOMRectList;
Range.prototype.getBoundingClientRect = () => new DOMRect();
afterEach(() => {
  cleanup();
  vi.clearAllMocks();
});

const conn = { id: "c", config: { driver: "sqlite", name: "s", advanced: { read_only: false, fetch_size: 500 } }, schema: { schemas: [] } } as never;
const ok = { status: "ok", result: { columns: [], rows: [], affected: 1, truncated: false, elapsed_ms: 1, pageable: false } };
const deferred = () => {
  let resolve!: (v: unknown) => void;
  const promise = new Promise((r) => (resolve = r));
  return { promise, resolve };
};
let header: (() => void) | null = null;
const open = (sql: string) =>
  render(
    <ConsoleView conn={conn} initialSql={sql} autoRun={false} active session="console:1" onSql={() => {}} onStatus={() => {}} onOpenHistory={() => {}} onOpenInEditor={() => {}} registerRun={(f) => (header = f ?? header)} onTxn={() => {}} />,
  );
const runAll = async () => {
  await act(async () => {
    fireEvent.keyDown(document.querySelector(".cm-content")!, { key: "Enter", keyCode: 13, ctrlKey: true, shiftKey: true });
  });
};
const sent = () => api.runQuery.mock.calls.map((c) => c[1]);

describe("the console", () => {
  it("runs and explains the statement at the cursor from its buttons", async () => {
    api.runQuery.mockResolvedValue(ok);
    api.explainQuery.mockReturnValue(new Promise(() => {}));
    open("select 1;\ndelete from t where id = 1");
    await act(async () => header!());
    expect(sent()).toEqual(["select 1"]);
    fireEvent.click(screen.getByRole("tab", { name: "Explain plan" }));
    expect(api.explainQuery).toHaveBeenCalledWith("c", "select 1", false);
  });

  it("sends no more of a script once it is closed", async () => {
    const first = deferred();
    api.runQuery.mockReturnValueOnce(first.promise).mockResolvedValue(ok);
    const { unmount } = open("insert into a values (1); insert into b values (1)");
    await runAll();
    unmount();
    await act(async () => first.resolve(ok));
    expect(sent()).toEqual(["insert into a values (1)"]);
  });

  it("finishes a running script before anything else is run, and says why", async () => {
    const first = deferred();
    api.runQuery.mockReturnValueOnce(first.promise).mockResolvedValue(ok);
    open("insert into a values (1); insert into b values (1)");
    await runAll();
    await act(async () => header!());
    expect(screen.getByText(/Still running/)).toBeTruthy();
    await act(async () => first.resolve(ok));
    expect(sent()).toEqual(["insert into a values (1)", "insert into b values (1)"]);
    expect(screen.queryByText(/Still running/)).toBeNull();
    await act(async () => header!());
    expect(sent()).toHaveLength(3);
  });

  it("forgets the open transaction when the connection is lost", async () => {
    saveSettings({ ...getSettings(), transaction: "manual" });
    api.runQuery.mockResolvedValueOnce(ok).mockResolvedValueOnce({ status: "error", error: { message: "gone", code: "session_lost", position: null, hint: null } });
    open("insert into a values (1)");
    await act(async () => header!());
    expect(screen.getByText(/Transaction open/)).toBeTruthy();
    await act(async () => header!());
    expect(screen.queryByText(/Transaction open/)).toBeNull();
    saveSettings({ ...getSettings(), transaction: "auto" });
  });

  it("says when Stop did not work", async () => {
    api.runQuery.mockReturnValue(new Promise(() => {}));
    api.cancelQuery.mockRejectedValueOnce({ code: "database", message: "server unreachable" });
    open("select 1");
    await act(async () => header!());
    await act(async () => fireEvent.click(screen.getByRole("button", { name: "Stop" })));
    expect(screen.getByText(/Could not stop it: server unreachable/)).toBeTruthy();
  });
});
