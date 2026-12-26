import { describe, expect, it } from "vitest";
import { dialogReducer } from "@/lib/hooks/useDialogs";

describe("which dialogs are open", () => {
  it("keeps each one on its own, so one can sit over another", () => {
    let s = dialogReducer({}, { name: "settings", value: { at: "updates" } });
    s = dialogReducer(s, { name: "updateAsk", value: true });
    expect(s).toEqual({ settings: { at: "updates" }, updateAsk: true });
    s = dialogReducer(s, { name: "updateAsk", value: undefined });
    expect(s).toEqual({ settings: { at: "updates" } });
  });

  it("changes nothing when closing what is not open", () => {
    const s = dialogReducer({}, { name: "search", value: true });
    expect(dialogReducer(s, { name: "settings", value: undefined })).toBe(s);
  });
});
