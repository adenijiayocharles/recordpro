// @vitest-environment jsdom
import { cleanup, render, screen } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, describe, expect, it, vi } from "vitest";
import { DocumentFields } from "@/components/mongo/DocumentFields";

afterEach(cleanup);

describe("DocumentFields", () => {
  it("lists the fields and opens a nested one only when it is in the open set", () => {
    const doc = { name: "Ada", address: { city: "London" } };
    const { rerender } = render(<DocumentFields value={doc} depth={0} path="d" open={new Set()} onToggle={() => undefined} />);
    expect(screen.getByText("name")).toBeTruthy();
    expect(screen.getByText("address")).toBeTruthy();
    expect(screen.queryByText("city")).toBeNull();
    rerender(<DocumentFields value={doc} depth={0} path="d" open={new Set(["d/address"])} onToggle={() => undefined} />);
    expect(screen.getByText("city")).toBeTruthy();
  });
  it("asks to toggle a nested field by its path", async () => {
    const onToggle = vi.fn();
    render(<DocumentFields value={{ tags: ["a", "b"] }} depth={0} path="doc1" open={new Set()} onToggle={onToggle} />);
    await userEvent.click(screen.getByRole("button", { name: "Expand tags" }));
    expect(onToggle).toHaveBeenCalledWith("doc1/tags");
  });
  it("gives a plain value no toggle", () => {
    render(<DocumentFields value={{ n: 1 }} depth={0} path="d" open={new Set()} onToggle={() => undefined} />);
    expect(screen.queryByRole("button")).toBeNull();
  });
});
