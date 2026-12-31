// @vitest-environment jsdom
import { cleanup, render, screen, waitFor } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, describe, expect, it, vi } from "vitest";
import { DropRoutineDialog } from "@/components/routines/DropRoutineDialog";
import { api } from "@/lib/api";
import type { Conn } from "@/lib/types";

afterEach(() => {
  cleanup();
  vi.restoreAllMocks();
});

describe("DropRoutineDialog", () => {
  it("drops only once the name is typed", async () => {
    const drop = vi.spyOn(api, "dropRoutine").mockResolvedValue(undefined);
    const onDone = vi.fn();
    render(<DropRoutineDialog conn={{ id: "c" } as Conn} schema="shop" routineKind="function" name="total" onClose={vi.fn()} onDone={onDone} />);
    expect(screen.getByLabelText("SQL preview").textContent).toBe("DROP FUNCTION `shop`.`total`;");
    const button = screen.getByRole<HTMLButtonElement>("button", { name: "Drop function" });
    expect(button.disabled).toBe(true);
    await userEvent.type(screen.getByRole("textbox"), "total");
    await userEvent.click(button);
    expect(drop).toHaveBeenCalledWith("c", "shop", "total", "function");
    await waitFor(() => expect(onDone).toHaveBeenCalled());
  });
});
