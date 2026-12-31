import { describe, expect, it } from "vitest";
import { visible } from "@/lib/app/visible";

describe("visible", () => {
  it("writes out everything that draws nothing", () => {
    expect(visible("a\u{e0041}b\u3164c\u2800d\ufe0fe\u115f")).toBe("a\\u{e0041}b\\u{3164}c\\u{2800}d\\u{fe0f}e\\u{115f}");
    expect(visible("tab\there\nand é 中 🙂")).toBe("tab\there\nand é 中 🙂");
  });
});
