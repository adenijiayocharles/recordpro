import { afterEach, describe, expect, it, vi } from "vitest";
import { keys, secretStore } from "@/lib/app/platform";

afterEach(() => vi.unstubAllGlobals());
const on = (platform: string) => vi.stubGlobal("navigator", { platform });

describe("wording for the system the app runs on", () => {
  it("names the Windows store and keys on Windows", () => {
    on("Win32");
    expect(secretStore()).toBe("Windows Credential Manager");
    expect(keys("Mod-Enter")).toBe("Ctrl+↵");
  });

  it("names the Mac ones otherwise", () => {
    on("MacIntel");
    expect(secretStore()).toBe("macOS Keychain");
    expect(keys("Mod-Enter")).toBe("⌘↵");
  });
});
