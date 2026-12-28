import { describe, expect, it } from "vitest";
import { historyTarget } from "@/lib/app/historyTarget";

const source = (id: string, name: string) => ({ id, name });
const open = (id: string, name: string) => ({ id, config: source(id, name) });
const saved = [source("prod", "shop"), source("dev", "shop"), source("one", "solo")];

describe("which data source a history entry runs on", () => {
  it("is the one it ran on, even when another has the same name", () => {
    const conns = [open("dev", "shop"), open("prod", "shop")];
    expect(historyTarget({ connection_id: "prod", connection: "shop" }, conns, saved).conn?.id).toBe("prod");
  });
  it("is never a namesake of one that is not connected", () => {
    const found = historyTarget({ connection_id: "prod", connection: "shop" }, [open("dev", "shop")], saved);
    expect(found).toEqual({ conn: null, why: "Connect to shop first" });
  });
  it("is nothing when its source was removed", () => {
    expect(historyTarget({ connection_id: "gone", connection: "solo" }, [open("one", "solo")], saved).conn).toBeNull();
  });
  it("for an older entry, is found by name only when one source has it", () => {
    expect(historyTarget({ connection_id: null, connection: "solo" }, [open("one", "solo")], saved).conn?.id).toBe("one");
    const two = historyTarget({ connection_id: null, connection: "shop" }, [open("dev", "shop")], saved);
    expect(two.conn).toBeNull();
    expect(two.why).toMatch(/Several data sources are called shop/);
  });
});
