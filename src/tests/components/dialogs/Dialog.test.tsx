// @vitest-environment jsdom
import { cleanup, fireEvent, render, screen } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, describe, expect, it, vi } from "vitest";
import { Dialog } from "@/components/dialogs/Dialog";

afterEach(cleanup);

describe("Dialog", () => {
  it("is named by its heading and closes from the X, the backdrop and Escape", async () => {
    const onClose = vi.fn();
    const { container } = render(
      <Dialog title="Export data" onClose={onClose}>
        <p>body</p>
      </Dialog>,
    );
    expect(screen.getByRole("dialog", { name: "Export data" })).toBeTruthy();
    await userEvent.click(screen.getByRole("button", { name: "Close" }));
    fireEvent.mouseDown(container.querySelector(".overlay")!);
    fireEvent.keyDown(window, { key: "Escape" });
    expect(onClose).toHaveBeenCalledTimes(3);
  });
  it("does not close from a click inside the panel", () => {
    const onClose = vi.fn();
    render(
      <Dialog title="T" onClose={onClose}>
        <p>body</p>
      </Dialog>,
    );
    fireEvent.mouseDown(screen.getByText("body"));
    expect(onClose).not.toHaveBeenCalled();
  });
  it("ignores every way out while busy", async () => {
    const onClose = vi.fn();
    const { container } = render(
      <Dialog title="T" onClose={onClose} busy>
        <p>body</p>
      </Dialog>,
    );
    expect((screen.getByRole("button", { name: "Close" }) as HTMLButtonElement).disabled).toBe(true);
    fireEvent.mouseDown(container.querySelector(".overlay")!);
    fireEvent.keyDown(window, { key: "Escape" });
    expect(onClose).not.toHaveBeenCalled();
  });
  it("can leave the X out, use a plain label, and submit as a form", () => {
    const onSubmit = vi.fn((e: { preventDefault: () => void }) => e.preventDefault());
    render(
      <Dialog label="Settings" title="Settings" onClose={() => undefined} closeButton={false} as="form" onSubmit={onSubmit} role="alertdialog">
        <button type="submit">Go</button>
      </Dialog>,
    );
    expect(screen.queryByRole("button", { name: "Close" })).toBeNull();
    expect(screen.getByRole("alertdialog", { name: "Settings" })).toBeTruthy();
    fireEvent.click(screen.getByRole("button", { name: "Go" }));
    expect(onSubmit).toHaveBeenCalledTimes(1);
  });
});

describe("Escape with one dialog over another", () => {
  it("closes only the one on top", () => {
    const under = vi.fn();
    const over = vi.fn();
    render(
      <>
        <Dialog title="Form" onClose={under}>
          x
        </Dialog>
        <Dialog title="Sure?" onClose={over}>
          y
        </Dialog>
      </>,
    );
    fireEvent.keyDown(document.body, { key: "Escape" });
    expect(over).toHaveBeenCalledTimes(1);
    expect(under).not.toHaveBeenCalled();
  });
});
