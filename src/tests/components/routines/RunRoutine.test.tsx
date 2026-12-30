// @vitest-environment jsdom
import { cleanup, render, screen, waitFor } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { RoutineView } from "@/components/routines/RoutineView";
import { api, type QueryResult, type RoutineDetail, type RoutineParameter, type RoutineRun } from "@/lib/api";
import type { Conn } from "@/lib/types";
import { fakeLayout } from "../../helpers/layout";

fakeLayout();
vi.mock("@/components/console/SqlEditor", () => ({
  SqlEditor: ({ initialDoc, onChange }: { initialDoc: string; onChange: (d: string) => void }) => <textarea aria-label="Routine code" defaultValue={initialDoc} onChange={(e) => onChange(e.target.value)} />,
}));

const conn = { id: "c", config: { id: "c", name: "my source", driver: "mysql", advanced: { read_only: false } }, schema: { version: "1", database: "shop", schemas: [] } } as unknown as Conn;

const param = (name: string, mode: RoutineParameter["mode"]): RoutineParameter => ({ name, mode, data_type: "int", type_label: "int" });
const detail = (parameters: RoutineParameter[]): RoutineDetail => ({ name: "p", kind: "procedure", definition: "CREATE PROCEDURE p() SELECT 1", sql_mode: "", charset: "utf8mb4", collation: "utf8mb4_bin", parameters, returns: null });

const result = (column: string, value: string): QueryResult => ({ columns: [{ name: column, data_type: "int" }], rows: [[value]], truncated: false, pageable: false, affected: null, elapsed_ms: 1 }) as unknown as QueryResult;
const ran = (over: Partial<RoutineRun> = {}): RoutineRun => ({ results: [result("first", "1"), result("second", "2")], output: result("total", "3"), more_results: false, error: null, ...over });

function view(run?: number) {
  const props = { conn, schema: "shop", routineKind: "procedure" as const, name: "p", active: true, run, onUnsaved: vi.fn(), onSaved: vi.fn(), onDrop: vi.fn(), onRefresh: vi.fn() };
  return render(<RoutineView {...props} />);
}

const button = (name: string) => screen.getByRole<HTMLButtonElement>("button", { name });
const ready = () => waitFor(() => expect(button("Run").disabled).toBe(false));

describe("Running a routine", () => {
  beforeEach(() => {
    vi.spyOn(api, "routineDetail").mockResolvedValue(detail([param("a", "in"), param("b", "out"), param("c", "inout")]));
    vi.spyOn(api, "runRoutine").mockResolvedValue(ran());
  });
  afterEach(() => {
    cleanup();
    vi.restoreAllMocks();
  });

  it("asks for each value it takes, with a NULL tick, and none for OUT", async () => {
    view();
    await ready();
    await userEvent.click(button("Run"));
    expect(screen.queryByRole("textbox", { name: /^b / })).toBeNull();
    await userEvent.type(screen.getByRole("textbox", { name: /^a / }), "5");
    await userEvent.click(screen.getByRole("checkbox", { name: "c is NULL" }));
    expect(screen.getByRole<HTMLInputElement>("textbox", { name: /^c / }).disabled).toBe(true);
    await userEvent.click(button("Run routine"));
    expect(vi.mocked(api.runRoutine).mock.calls[0].slice(0, 5)).toEqual(["c", "shop", "p", "procedure", ["5", null]]);
  });

  it("shows each result and the output values in tabs of their own", async () => {
    vi.mocked(api.routineDetail).mockResolvedValue(detail([]));
    view();
    await ready();
    await userEvent.click(button("Run"));
    expect(screen.queryByRole("button", { name: "Run routine" })).toBeNull();
    await screen.findByRole("tab", { name: "Result 1" });
    expect(screen.queryByText("first")).not.toBeNull();
    await userEvent.click(screen.getByRole("tab", { name: "Result 2" }));
    expect(screen.queryByText("second")).not.toBeNull();
    await userEvent.click(screen.getByRole("tab", { name: "Output" }));
    expect(screen.queryByText("total")).not.toBeNull();
  });

  it("shows an error along with the results that arrived", async () => {
    vi.mocked(api.routineDetail).mockResolvedValue(detail([]));
    vi.mocked(api.runRoutine).mockResolvedValue(ran({ output: null, error: { message: "it broke", position: null, code: null, hint: null } }));
    view();
    await ready();
    await userEvent.click(button("Run"));
    expect((await screen.findByRole("alert")).textContent).toContain("it broke");
    expect(screen.queryByRole("tab", { name: "Result 1" })).not.toBeNull();
  });

  it("can be stopped while it runs", async () => {
    vi.mocked(api.routineDetail).mockResolvedValue(detail([]));
    vi.mocked(api.runRoutine).mockReturnValue(new Promise(() => undefined));
    const stop = vi.spyOn(api, "stopRoutine").mockResolvedValue(true);
    view();
    await ready();
    await userEvent.click(button("Run"));
    await userEvent.click(await screen.findByRole("button", { name: "Stop" }));
    const console = vi.mocked(api.runRoutine).mock.calls[0][5];
    expect(stop).toHaveBeenCalledWith("c", console);
  });

  it("runs once for each request, not again when a save reloads the code", async () => {
    vi.mocked(api.routineDetail).mockResolvedValue(detail([]));
    vi.spyOn(api, "previewRoutineSave").mockResolvedValue({ statements: ["DROP", "CREATE"], grants: [], grants_unknown: false });
    vi.spyOn(api, "saveRoutine").mockResolvedValue({ outcome: "saved", name: "p", kind: "procedure", warnings: [] });
    view(1);
    await waitFor(() => expect(api.runRoutine).toHaveBeenCalledTimes(1));
    await userEvent.type(await screen.findByRole("textbox", { name: "Routine code" }), " ");
    await userEvent.click(button("Save"));
    await userEvent.click(await screen.findByRole("button", { name: "Save routine" }));
    await waitFor(() => expect(api.routineDetail).toHaveBeenCalledTimes(2));
    await ready();
    expect(api.runRoutine).toHaveBeenCalledTimes(1);
  });

  it("says how to stop it for as long as it runs", async () => {
    vi.mocked(api.routineDetail).mockResolvedValue(detail([]));
    let finish: (r: RoutineRun) => void = () => undefined;
    vi.mocked(api.runRoutine).mockReturnValue(new Promise((r) => (finish = r)));
    const stop = vi.spyOn(api, "stopRoutine").mockResolvedValue(true);
    const onRunning = vi.fn();
    render(<RoutineView conn={conn} schema="shop" routineKind="procedure" name="p" active onUnsaved={vi.fn()} onSaved={vi.fn()} onDrop={vi.fn()} onRefresh={vi.fn()} onRunning={onRunning} />);
    await ready();
    await userEvent.click(button("Run"));
    await waitFor(() => expect(onRunning).toHaveBeenLastCalledWith(expect.any(Function)));
    await onRunning.mock.lastCall![0]();
    expect(stop).toHaveBeenCalledWith("c", vi.mocked(api.runRoutine).mock.calls[0][5]);
    finish(ran());
    await waitFor(() => expect(onRunning).toHaveBeenLastCalledWith(null));
  });

  it("opens the form when the tab was opened to run", async () => {
    view(1);
    expect(await screen.findByRole("button", { name: "Run routine" })).toBeDefined();
  });
});
