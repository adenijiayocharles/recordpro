import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { createUpdater, updateFromMenu, type Found } from "@/lib/app/updater";

const found = (version = "0.2.0", install?: Found["install"]): Found => ({
  version,
  notes: "Fixes",
  install: install ?? (async () => {}),
});

function make(check: () => Promise<Found | null>, relaunch = vi.fn(async () => {})) {
  return { u: createUpdater({ check, relaunch, restartWait: 5 }), relaunch };
}

describe("checkNow", () => {
  it("reports an update when one is found", async () => {
    const { u } = make(async () => found("0.2.0"));
    await u.checkNow();
    expect(u.getState()).toEqual({ phase: "available", version: "0.2.0", notes: "Fixes" });
  });

  it("reports up to date when nothing is newer", async () => {
    const { u } = make(async () => null);
    await u.checkNow();
    expect(u.getState().phase).toBe("uptodate");
  });

  it("shows the error for a manual check", async () => {
    const { u } = make(async () => {
      throw new Error("offline");
    });
    await u.checkNow();
    expect(u.getState()).toEqual({ phase: "error", message: "offline" });
  });

  it("stays quiet when a background check fails", async () => {
    const { u } = make(async () => {
      throw new Error("offline");
    });
    await u.checkNow({ quiet: true });
    expect(u.getState().phase).toBe("idle");
  });

  it("does not start a second check while one is running", async () => {
    let release: (f: Found | null) => void = () => {};
    const check = vi.fn(() => new Promise<Found | null>((r) => (release = r)));
    const { u } = make(check);
    const first = u.checkNow();
    await u.checkNow();
    expect(check).toHaveBeenCalledTimes(1);
    release(null);
    await first;
  });

  it("keeps a found update when a later background check fails", async () => {
    let n = 0;
    const { u } = make(async () => {
      if (n++ === 0) return found("0.2.0");
      throw new Error("offline");
    });
    await u.checkNow();
    await u.checkNow({ quiet: true });
    expect(u.getState().phase).toBe("available");
  });
});

describe("install", () => {
  it("downloads with progress, then restarts", async () => {
    const seen: string[] = [];
    const { u, relaunch } = make(async () =>
      found("0.2.0", async (progress) => {
        progress(50, 200);
        seen.push(JSON.stringify(u.getState()));
      }),
    );
    await u.checkNow();
    await u.install();
    expect(seen[0]).toContain('"phase":"downloading"');
    expect(seen[0]).toContain('"done":50');
    expect(relaunch).toHaveBeenCalledTimes(1);
  });

  it("says so when the restart does not happen after installing", async () => {
    const { u } = make(async () => found("0.2.0"));
    await u.checkNow();
    const seen: string[] = [];
    u.subscribe(() => seen.push(u.getState().phase));
    await u.install();
    expect(seen).toContain("installed");
    const s = u.getState();
    expect(s.phase).toBe("error");
    expect(s.phase === "error" && s.message).toContain("0.2.0 is installed");
  });

  it("does nothing when no update is waiting", async () => {
    const { u, relaunch } = make(async () => null);
    await u.checkNow();
    await u.install();
    expect(relaunch).not.toHaveBeenCalled();
  });

  it("shows an error and does not restart when the download fails", async () => {
    const { u, relaunch } = make(async () =>
      found("0.2.0", async () => {
        throw new Error("signature mismatch");
      }),
    );
    await u.checkNow();
    await u.install();
    expect(u.getState()).toEqual({ phase: "error", message: "signature mismatch" });
    expect(relaunch).not.toHaveBeenCalled();
  });
});

describe("schedule", () => {
  beforeEach(() => vi.useFakeTimers());
  afterEach(() => vi.useRealTimers());

  it("checks after the start delay, then at every interval", async () => {
    const check = vi.fn(async () => null);
    const { u } = make(check);
    const stop = u.schedule(() => true, { first: 10_000, every: 60_000 });
    await vi.advanceTimersByTimeAsync(9_999);
    expect(check).toHaveBeenCalledTimes(0);
    await vi.advanceTimersByTimeAsync(1);
    expect(check).toHaveBeenCalledTimes(1);
    await vi.advanceTimersByTimeAsync(60_000);
    expect(check).toHaveBeenCalledTimes(2);
    stop();
    await vi.advanceTimersByTimeAsync(120_000);
    expect(check).toHaveBeenCalledTimes(2);
  });

  it("skips a check while the setting is off, and resumes when it is on", async () => {
    const check = vi.fn(async () => null);
    const { u } = make(check);
    let on = false;
    const stop = u.schedule(() => on, { first: 1_000, every: 5_000 });
    await vi.advanceTimersByTimeAsync(6_000);
    expect(check).toHaveBeenCalledTimes(0);
    on = true;
    await vi.advanceTimersByTimeAsync(5_000);
    expect(check).toHaveBeenCalledTimes(1);
    stop();
  });
});

describe("installing over unsaved work", () => {
  it("asks after the download, and does not restart on a no", async () => {
    const order: string[] = [];
    const { u, relaunch } = make(async () => found("0.2.0", async () => void order.push("downloaded")));
    await u.checkNow();
    await u.install(async () => {
      order.push("asked");
      return false;
    });
    expect(order).toEqual(["downloaded", "asked"]);
    expect(relaunch).not.toHaveBeenCalled();
    expect(u.getState()).toEqual({ phase: "ready", version: "0.2.0" });
  });

  it("restarts later once the answer is yes, and keeps waiting on a no", async () => {
    const { u, relaunch } = make(async () => found("0.2.0"));
    await u.checkNow();
    await u.install(async () => false);
    await u.restart(async () => false);
    expect(u.getState().phase).toBe("ready");
    await u.restart(async () => true);
    expect(relaunch).toHaveBeenCalledOnce();
  });

  it("does not check again or install twice while waiting for the restart", async () => {
    const check = vi.fn(async () => found("0.2.0"));
    const { u } = make(check);
    await u.checkNow();
    await u.install(async () => false);
    await u.checkNow();
    expect(check).toHaveBeenCalledTimes(1);
    expect(u.getState().phase).toBe("ready");
  });
});

describe("an installer that closes the app", () => {
  it("runs only after the person agrees to restart", async () => {
    const finish = vi.fn(async () => {});
    const { u, relaunch } = make(async () => ({ ...found("0.2.0"), finish }));
    await u.checkNow();
    await u.install(async () => false);
    expect(u.getState()).toEqual({ phase: "ready", version: "0.2.0" });
    expect(finish).not.toHaveBeenCalled();
    await u.restart(async () => true);
    expect(finish).toHaveBeenCalledTimes(1);
    expect(relaunch).toHaveBeenCalledTimes(1);
  });

  it("reports a failure to install and does not restart", async () => {
    const finish = vi.fn(async () => {
      throw new Error("blocked");
    });
    const { u, relaunch } = make(async () => ({ ...found("0.2.0"), finish }));
    await u.checkNow();
    await u.install(async () => true);
    expect(u.getState()).toEqual({ phase: "error", message: "blocked" });
    expect(relaunch).not.toHaveBeenCalled();
  });
});

describe("Update and Restart in the File menu", () => {
  const ui = () => ({ ask: vi.fn(), showStatus: vi.fn(), mayRestart: vi.fn(async () => false) });
  const found = { version: "9.9.9", notes: null, install: async () => {} };

  it("checks first, showing where the answer appears, and asks before installing what it finds", async () => {
    const check = vi.fn(async () => found);
    const u = createUpdater({ check, relaunch: async () => {} });
    const screen = ui();
    await updateFromMenu(u, screen);
    expect(screen.showStatus).toHaveBeenCalled();
    expect(screen.ask).toHaveBeenCalled();
    // Asked again with the update already known, it goes straight to the question.
    const again = ui();
    await updateFromMenu(u, again);
    expect(again.showStatus).not.toHaveBeenCalled();
    expect(again.ask).toHaveBeenCalled();
    expect(check).toHaveBeenCalledTimes(1);
  });

  it("asks nothing when there is nothing newer", async () => {
    const screen = ui();
    await updateFromMenu(createUpdater({ check: async () => null, relaunch: async () => {} }), screen);
    expect(screen.showStatus).toHaveBeenCalled();
    expect(screen.ask).not.toHaveBeenCalled();
  });

  it("restarts into an update already installed", async () => {
    const u = createUpdater({ check: async () => found, relaunch: async () => {} });
    await u.checkNow();
    await u.install(async () => false);
    const screen = ui();
    await updateFromMenu(u, screen);
    expect(screen.mayRestart).toHaveBeenCalled();
    expect(screen.ask).not.toHaveBeenCalled();
  });
});
