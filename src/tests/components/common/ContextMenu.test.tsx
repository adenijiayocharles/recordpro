// @vitest-environment jsdom
import { cleanup, fireEvent, render, screen } from "@testing-library/react";
import { useState } from "react";
import { afterEach, describe, expect, it } from "vitest";
import { ContextMenu } from "@/components/common/ContextMenu";

afterEach(cleanup);

function Page() {
  const [open, setOpen] = useState(false);
  return (
    <>
      <button type="button" onClick={() => setOpen(true)}>
        orders
      </button>
      {open && <ContextMenu x={0} y={0} items={[{ label: "Rename" }]} onClose={() => setOpen(false)} />}
    </>
  );
}

describe("a context menu", () => {
  it("gives the focus back to where it came from", () => {
    render(<Page />);
    const item = screen.getByRole("button", { name: "orders" });
    item.focus();
    fireEvent.click(item);
    const menu = screen.getByRole("menu");
    expect(document.activeElement).toBe(menu);
    fireEvent.keyDown(menu, { key: "Escape" });
    expect(document.activeElement).toBe(item);
  });
});
