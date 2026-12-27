import { describe, expect, it } from "vitest";
import { errorCode, errorMessage } from "@/lib/api";

describe("errors from the backend", () => {
  it("reads the message and the kind", () => {
    const e = { code: "tunnel", message: "SSH tunnel: gone" };
    expect(errorMessage(e)).toBe("SSH tunnel: gone");
    expect(errorCode(e)).toBe("tunnel");
  });

  it("still reads plain text and thrown errors, which have no kind", () => {
    expect(errorMessage("text")).toBe("text");
    expect(errorMessage(new Error("thrown"))).toBe("thrown");
    expect(errorMessage({ odd: 1 })).toBe("Something went wrong");
    expect(errorCode(new Error("thrown"))).toBeUndefined();
    expect(errorCode(null)).toBeUndefined();
  });
});
