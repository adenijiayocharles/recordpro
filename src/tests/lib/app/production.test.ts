import { afterEach, describe, expect, it } from "vitest";
import { CANCELLED, guard, markProduction, setProductionAsker } from "@/lib/app/production";

afterEach(() => {
  setProductionAsker(null);
  markProduction("a", false);
});

describe("guard", () => {
  it("lets writes through on a source that is not production, without asking", async () => {
    let asked = false;
    setProductionAsker(async () => ((asked = true), true));
    await guard("a", "x");
    expect(asked).toBe(false);
  });
  it("asks on a production source and goes ahead on a yes", async () => {
    markProduction("a", true);
    const seen: string[] = [];
    setProductionAsker(async (what) => (seen.push(what), true));
    await guard("a", "delete a document");
    expect(seen).toEqual(["delete a document"]);
  });
  it("stops on a no, and when nobody can be asked", async () => {
    markProduction("a", true);
    setProductionAsker(async () => false);
    await expect(guard("a", "x")).rejects.toThrow(CANCELLED);
    setProductionAsker(null);
    await expect(guard("a", "x")).rejects.toThrow(CANCELLED);
  });
  it("only guards the source that is marked", async () => {
    markProduction("a", true);
    setProductionAsker(async () => false);
    await guard("b", "x");
  });
});

describe("guard's answer", () => {
  it("is true only when the person was asked and said yes, which the backend requires", async () => {
    setProductionAsker(async () => true);
    markProduction("answer-prod", true);
    markProduction("answer-dev", false);
    await expect(guard("answer-prod", "x")).resolves.toBe(true);
    await expect(guard("answer-dev", "x")).resolves.toBe(false);
  });
});
