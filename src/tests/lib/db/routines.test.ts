import { describe, expect, it } from "vitest";
import { routineKey, routineTemplate } from "@/lib/db/routines";

describe("routines", () => {
  it("starts each kind with its own template", () => {
    expect(routineTemplate("procedure")).toMatch(/^CREATE PROCEDURE new_procedure\(\)\nBEGIN\n/);
    expect(routineTemplate("function")).toMatch(/^CREATE FUNCTION new_function\(.*\)\nRETURNS /);
  });

  it("keys a tab by everything that tells routines apart", () => {
    expect(routineKey("c", "shop", "function", "total")).toBe("routine:c/shop/function/total");
    expect(routineKey("c", "shop", "procedure", "total")).not.toBe(routineKey("c", "shop", "function", "total"));
  });
});
