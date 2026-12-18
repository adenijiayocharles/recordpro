// @vitest-environment jsdom
import { cleanup, render, screen } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { useState } from "react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { ErrorBoundary } from "@/components/common/ErrorBoundary";

afterEach(cleanup);
// React logs the error it catches; the test expects that, so keep the output quiet.
beforeEach(() => vi.spyOn(console, "error").mockImplementation(() => undefined));

let shouldThrow = true;
function Bomb() {
  if (shouldThrow) throw new Error("boom");
  return <p>all fine</p>;
}

describe("ErrorBoundary", () => {
  it("shows what failed instead of a blank window, and recovers on Try again", async () => {
    shouldThrow = true;
    render(
      <ErrorBoundary what="the Orders tab">
        <Bomb />
      </ErrorBoundary>,
    );
    expect(screen.getByRole("alert").textContent).toContain("Something went wrong in the Orders tab");
    expect(screen.getByText("boom")).toBeTruthy();
    shouldThrow = false;
    await userEvent.click(screen.getByRole("button", { name: "Try again" }));
    expect(screen.getByText("all fine")).toBeTruthy();
  });

  it("leaves a healthy neighbour alone", () => {
    shouldThrow = true;
    function Page() {
      const [n] = useState(1);
      return (
        <>
          <ErrorBoundary what="one tab">
            <Bomb />
          </ErrorBoundary>
          <p>neighbour {n}</p>
        </>
      );
    }
    render(<Page />);
    expect(screen.getByText("neighbour 1")).toBeTruthy();
  });

  it("offers a reload when the whole window failed", () => {
    shouldThrow = true;
    render(
      <ErrorBoundary what="RecordPro" reload>
        <Bomb />
      </ErrorBoundary>,
    );
    expect(screen.getByRole("button", { name: "Reload the app" })).toBeTruthy();
  });
});
