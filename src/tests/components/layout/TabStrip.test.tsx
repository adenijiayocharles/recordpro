// @vitest-environment jsdom
import { cleanup, fireEvent, render, screen } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import { TabStrip } from "@/components/layout/TabStrip";
import type { Tab } from "@/lib/types";

Element.prototype.scrollIntoView = () => {};
afterEach(cleanup);

const tabs: Tab[] = ["a", "b", "c"].map((key) => ({ key, kind: "history", title: key }));

describe("the tab strip from the keyboard", () => {
  it("moves with the arrows, Home and End, going round at the ends", () => {
    const onSelect = vi.fn();
    render(<TabStrip tabs={tabs} activeKey="a" onSelect={onSelect} onClose={() => {}} />);
    const tab = (name: string) => screen.getByRole("tab", { name });
    tab("a").focus();
    for (const [key, to] of [["ArrowRight", "b"], ["ArrowLeft", "a"], ["ArrowLeft", "c"], ["Home", "a"], ["End", "c"]]) {
      fireEvent.keyDown(document.activeElement!, { key });
      expect(document.activeElement).toBe(tab(to));
      expect(onSelect).toHaveBeenLastCalledWith(to);
    }
  });
});
