// @vitest-environment jsdom
import { cleanup, fireEvent, render, screen } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import { useKeyboardMenu } from "@/lib/hooks/useKeyboardMenu";

afterEach(cleanup);

function Page({ onMenu }: { onMenu: () => void }) {
  useKeyboardMenu();
  return (
    <div onContextMenu={onMenu}>
      <button type="button">orders</button>
      <input aria-label="filter" />
    </div>
  );
}

describe("opening a right-click menu from the keyboard", () => {
  it.each([
    ["F10", true],
    ["ContextMenu", false],
  ])("asks what has the focus for its menu on %s", (key, shiftKey) => {
    const onMenu = vi.fn();
    render(<Page onMenu={onMenu} />);
    const item = screen.getByRole("button");
    item.focus();
    fireEvent.keyDown(item, { key, shiftKey });
    expect(onMenu).toHaveBeenCalledTimes(1);
  });

  it("leaves text boxes their own menu, and F10 alone", () => {
    const onMenu = vi.fn();
    render(<Page onMenu={onMenu} />);
    const box = screen.getByLabelText("filter");
    box.focus();
    fireEvent.keyDown(box, { key: "F10", shiftKey: true });
    screen.getByRole("button").focus();
    fireEvent.keyDown(screen.getByRole("button"), { key: "F10" });
    expect(onMenu).not.toHaveBeenCalled();
  });
});
