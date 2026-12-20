import { describe, expect, it } from "vitest";
// @ts-expect-error plain JS module with no type declarations
import { nextVersion } from "../../../scripts/next-version.mjs";

const next = nextVersion as (tags: string[], labels: string[]) => string;

describe("nextVersion", () => {
  it("starts at 0.1.0 when there are no tags", () => {
    expect(next([], [])).toBe("0.1.0");
  });
  it("adds 1 to the patch by default", () => {
    expect(next(["v0.1.0"], [])).toBe("0.1.1");
  });
  it("compares numerically, not as text", () => {
    expect(next(["v0.1.9", "v0.1.10"], [])).toBe("0.1.11");
  });
  it("bumps minor and resets patch", () => {
    expect(next(["v0.1.4"], ["minor"])).toBe("0.2.0");
  });
  it("bumps major and resets the rest", () => {
    expect(next(["v0.1.4"], ["major"])).toBe("1.0.0");
  });
  it("lets major win over minor", () => {
    expect(next(["v0.1.4"], ["minor", "major"])).toBe("1.0.0");
  });
  it("ignores tags that are not plain vX.Y.Z", () => {
    expect(next(["v1.0.0-beta", "latest", "v0.3.2"], [])).toBe("0.3.3");
  });
});
