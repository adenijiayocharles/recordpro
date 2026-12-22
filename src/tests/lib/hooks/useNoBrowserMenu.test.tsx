// @vitest-environment jsdom
import { cleanup, render } from "@testing-library/react";
import { afterEach, describe, expect, it } from "vitest";
import { useNoBrowserMenu } from "@/lib/hooks/useNoBrowserMenu";

function Page() {
  useNoBrowserMenu();
  return (
    <div>
      <p data-testid="text">plain text</p>
      <input data-testid="field" />
      <textarea data-testid="area" />
      <input data-testid="box" type="checkbox" />
      <div data-testid="edit" contentEditable suppressContentEditableWarning>
        <span data-testid="inner">code</span>
      </div>
    </div>
  );
}

afterEach(cleanup);

/** True when the page cancelled the event, so the system menu would not open. */
const blocked = (el: Element) => {
  const e = new MouseEvent("contextmenu", { bubbles: true, cancelable: true });
  el.dispatchEvent(e);
  return e.defaultPrevented;
};

describe("useNoBrowserMenu", () => {
  it("blocks the system menu on ordinary content and on controls with no text", () => {
    const { getByTestId } = render(<Page />);
    expect(blocked(getByTestId("text"))).toBe(true);
    expect(blocked(getByTestId("box"))).toBe(true);
    expect(blocked(document.body)).toBe(true);
  });

  it("keeps it in text boxes and editable areas so Cut, Copy and Paste still work", () => {
    const { getByTestId } = render(<Page />);
    expect(blocked(getByTestId("field"))).toBe(false);
    expect(blocked(getByTestId("area"))).toBe(false);
    expect(blocked(getByTestId("inner"))).toBe(false);
  });

  it("stops blocking once the page is gone", () => {
    const { getByTestId, unmount } = render(<Page />);
    const text = getByTestId("text");
    unmount();
    const e = new MouseEvent("contextmenu", { bubbles: true, cancelable: true });
    document.body.dispatchEvent(e);
    expect(e.defaultPrevented).toBe(false);
    expect(text).toBeTruthy();
  });
});
