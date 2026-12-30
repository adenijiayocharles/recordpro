// @vitest-environment jsdom
import { cleanup, render, screen, waitFor } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { RoutineView } from "@/components/routines/RoutineView";
import { api, type RoutineDetail } from "@/lib/api";
import type { Conn } from "@/lib/types";

// The real editor needs layout that jsdom lacks; what matters here is its text.
vi.mock("@/components/console/SqlEditor", () => ({
  SqlEditor: ({ initialDoc, onChange }: { initialDoc: string; onChange: (d: string) => void }) => (
    <textarea aria-label="Routine code" defaultValue={initialDoc} onChange={(e) => onChange(e.target.value)} />
  ),
}));

const conn = (readOnly = false) =>
  ({
    id: "c",
    config: { id: "c", name: "my source", driver: "mysql", advanced: { read_only: readOnly } },
    schema: { version: "1", database: "shop", schemas: [] },
  }) as unknown as Conn;

const detail: RoutineDetail = {
  name: "p",
  kind: "procedure",
  definition: "CREATE PROCEDURE p() SELECT 1",
  sql_mode: "",
  charset: "utf8mb4",
  collation: "utf8mb4_bin",
  parameters: [],
  returns: null,
};

const plan = { statements: ["DROP PROCEDURE `shop`.`p`", "CREATE PROCEDURE p() SELECT 2"], grants: [] as string[], grants_unknown: false };

function view(over: Partial<Parameters<typeof RoutineView>[0]> = {}) {
  const props = {
    conn: conn(),
    schema: "shop",
    routineKind: "procedure" as const,
    name: "p",
    active: true,
    onUnsaved: vi.fn(),
    onSaved: vi.fn(),
    onDrop: vi.fn(),
    onRefresh: vi.fn(),
    ...over,
  };
  render(<RoutineView {...props} />);
  return props;
}

const code = () => screen.findByRole<HTMLTextAreaElement>("textbox", { name: "Routine code" });
const button = (name: string) => screen.getByRole<HTMLButtonElement>("button", { name });
const edit = async () => {
  const box = await code();
  await userEvent.clear(box);
  await userEvent.type(box, "CREATE PROCEDURE p() SELECT 2");
};

describe("RoutineView", () => {
  beforeEach(() => {
    vi.spyOn(api, "routineDetail").mockResolvedValue(detail);
    vi.spyOn(api, "previewRoutineSave").mockResolvedValue(plan);
    vi.spyOn(api, "saveRoutine").mockResolvedValue({ outcome: "saved", name: "p", kind: "procedure", warnings: [] });
  });
  afterEach(() => {
    cleanup();
    vi.restoreAllMocks();
  });

  it("shows the code, and offers Save once it changes", async () => {
    const props = view();
    expect((await code()).value).toBe(detail.definition);
    expect(button("Save").disabled).toBe(true);
    await edit();
    expect(button("Save").disabled).toBe(false);
    await waitFor(() => expect(props.onUnsaved).toHaveBeenLastCalledWith(true));
  });

  it("shows what will run before saving it", async () => {
    const props = view();
    await edit();
    await userEvent.click(button("Save"));
    expect((await screen.findByLabelText("SQL preview")).textContent).toContain("DROP PROCEDURE");
    expect(api.saveRoutine).not.toHaveBeenCalled();
    await userEvent.click(button("Save routine"));
    expect(api.saveRoutine).toHaveBeenCalledWith("c", "shop", "CREATE PROCEDURE p() SELECT 2", detail, false);
    await waitFor(() => expect(props.onSaved).toHaveBeenCalledWith("procedure", "p"));
    expect(props.onRefresh).toHaveBeenCalled();
  });

  it("needs a tick when permissions may be lost", async () => {
    vi.mocked(api.previewRoutineSave).mockResolvedValue({ ...plan, grants_unknown: true });
    view();
    await edit();
    await userEvent.click(button("Save"));
    await screen.findByRole("button", { name: "Save routine" });
    expect(button("Save routine").disabled).toBe(true);
    await userEvent.click(screen.getByRole("checkbox", { name: /may be removed/ }));
    await userEvent.click(button("Save routine"));
    expect(vi.mocked(api.saveRoutine).mock.calls[0][4]).toBe(true);
  });

  it("keeps the old code on screen to copy when it could not be put back", async () => {
    vi.mocked(api.saveRoutine).mockResolvedValue({ outcome: "lost", error: "gone wrong", definition: "CREATE PROCEDURE p() SELECT 1", grants: [] });
    view();
    await edit();
    await userEvent.click(button("Save"));
    await userEvent.click(await screen.findByRole("button", { name: "Save routine" }));
    expect((await screen.findByRole("alert")).textContent).toContain("gone wrong");
    expect(button("Copy the old code")).toBeDefined();
    expect((await code()).value).toContain("SELECT 2");
  });

  it("says why hidden code cannot be shown or saved", async () => {
    vi.mocked(api.routineDetail).mockResolvedValue({ ...detail, definition: null });
    view();
    await screen.findByText(/does not let this user see/);
    expect(button("Save").disabled).toBe(true);
    expect(button("Run").disabled).toBe(false);
  });

  it("starts a new routine from a template that can be saved as it is", async () => {
    view({ name: null, routineKind: "function" });
    expect((await code()).value).toMatch(/^CREATE FUNCTION new_function/);
    expect(api.routineDetail).not.toHaveBeenCalled();
    expect(button("Save").disabled).toBe(false);
    expect(button("Run").disabled).toBe(true);
  });

  it("only shows on a read-only source", async () => {
    view({ conn: conn(true) });
    await code();
    for (const name of ["Save", "Run", "Drop"]) expect(button(name).disabled).toBe(true);
  });

  const save = async () => {
    await userEvent.click(button("Save"));
    await userEvent.click(await screen.findByRole("button", { name: "Save routine" }));
  };
  const lost = { outcome: "lost" as const, error: "boom", definition: "CREATE PROCEDURE p() SELECT 1", grants: ["GRANT EXECUTE ON PROCEDURE `shop`.`p` TO `bob`@`%`"] };

  it("keeps the old code on screen until a save succeeds", async () => {
    vi.mocked(api.saveRoutine).mockResolvedValueOnce(lost);
    const props = view();
    await edit();
    await save();
    await screen.findByRole("button", { name: "Copy the old code" });
    expect(screen.getByRole("alert").textContent).toContain("GRANT EXECUTE");
    expect(props.onUnsaved).toHaveBeenLastCalledWith(true);
    vi.mocked(api.previewRoutineSave).mockRejectedValueOnce({ code: "x", message: "still broken" });
    await userEvent.click(button("Save"));
    await screen.findByText("still broken");
    expect(button("Copy the old code")).toBeDefined();
    // The next one creates it again, and says what to grant.
    await save();
    expect(vi.mocked(api.saveRoutine).mock.calls[1][3]).toMatchObject({ gone: true });
    await waitFor(() => expect(screen.queryByRole("button", { name: "Copy the old code" })).toBeNull());
    expect(await screen.findByText(/GRANT EXECUTE/)).toBeDefined();
  });

  it("takes what was saved as the new starting point, warnings or not", async () => {
    vi.mocked(api.saveRoutine).mockResolvedValue({ outcome: "saved", name: "p", kind: "procedure", warnings: ["GRANT x: denied"] });
    view();
    await edit();
    vi.mocked(api.routineDetail).mockResolvedValue({ ...detail, definition: "CREATE PROCEDURE p() SELECT 2" });
    await save();
    await waitFor(() => expect(api.routineDetail).toHaveBeenCalledTimes(2));
    expect((await code()).value).toBe("CREATE PROCEDURE p() SELECT 2");
    expect(button("Save").disabled).toBe(true);
    expect(screen.getByRole("alert").textContent).toContain("GRANT x: denied");
  });
});
