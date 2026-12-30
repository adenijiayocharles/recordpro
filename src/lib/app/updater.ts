import { useSyncExternalStore } from "react";
import { getVersion } from "@tauri-apps/api/app";
import { check as checkPlugin } from "@tauri-apps/plugin-updater";
import { relaunch } from "@tauri-apps/plugin-process";
import { api } from "@/lib/api";
import { isWindows } from "@/lib/app/platform";

/** What the update screens show. The download state carries progress so a bar can be drawn. */
export type UpdateState =
  | { phase: "idle" }
  | { phase: "checking" }
  | { phase: "uptodate" }
  | { phase: "available"; version: string; notes: string | null }
  | { phase: "downloading"; version: string; done: number; total: number | null }
  | { phase: "installed"; version: string }
  /** Installed, and waiting to restart because something was unsaved. */
  | { phase: "ready"; version: string }
  | { phase: "error"; message: string };

/** A newer release the server offered. `install` downloads it, checks its signature and swaps the app in place. */
export interface Found {
  version: string;
  notes: string | null;
  install: (progress: (done: number, total: number | null) => void) => Promise<void>;
  /** Where installing closes the app (Windows), `install` only downloads and this installs. */
  finish?: () => Promise<void>;
}

interface Deps {
  check: () => Promise<Found | null>;
  relaunch: () => Promise<void>;
  /** How long to wait after asking for a restart before saying it did not happen (ms). */
  restartWait?: number;
}

const message = (e: unknown) => (e instanceof Error ? e.message : String(e));

/** The update logic with its outside world passed in, so it can be tested without a network. */
export function createUpdater(deps: Deps) {
  let state: UpdateState = { phase: "idle" };
  let pending: Found | null = null;
  const listeners = new Set<() => void>();
  const set = (s: UpdateState) => {
    state = s;
    listeners.forEach((l) => l());
  };
  const busy = () => ["checking", "downloading", "installed", "ready"].includes(state.phase);

  /** Ask the server. `quiet` is for background checks: a failure leaves the screen as it was. */
  async function checkNow(opts: { quiet?: boolean } = {}) {
    if (busy()) return;
    const before = state;
    set({ phase: "checking" });
    try {
      const f = await deps.check();
      pending = f;
      set(f ? { phase: "available", version: f.version, notes: f.notes } : { phase: "uptodate" });
    } catch (e) {
      set(opts.quiet ? (before.phase === "checking" ? { phase: "idle" } : before) : { phase: "error", message: message(e) });
    }
  }

  /**
   * Download, install and restart. `mayRestart` is asked only once the download is done, so it
   * covers whatever was typed while it ran; on a no the app stays open until `restart`.
   */
  async function install(mayRestart: () => Promise<boolean> = async () => true) {
    const f = pending;
    if (!f || state.phase !== "available") return;
    set({ phase: "downloading", version: f.version, done: 0, total: null });
    try {
      await f.install((done, total) => set({ phase: "downloading", version: f.version, done, total }));
      set({ phase: "ready", version: f.version });
      await restart(mayRestart);
    } catch (e) {
      set({ phase: "error", message: message(e) });
    }
  }

  /** Restart into the version already installed. */
  async function restart(mayRestart: () => Promise<boolean> = async () => true) {
    if (state.phase !== "ready") return;
    const { version } = state;
    if (!(await mayRestart())) return;
    set({ phase: "installed", version });
    try {
      await pending?.finish?.();
      await deps.relaunch();
      // A restart ends this process, so getting here means it did not happen.
      await new Promise((r) => setTimeout(r, deps.restartWait ?? 4000));
      set({
        phase: "error",
        message: `Version ${version} is installed, but RecordPro did not restart by itself. Quit it and open it again.`,
      });
    } catch (e) {
      set({ phase: "error", message: message(e) });
    }
  }

  /** Check once after `first` ms, then every `every` ms, but only while `enabled()` says so. Returns a function that stops it. */
  function schedule(enabled: () => boolean, t: { first: number; every: number }) {
    const run = () => {
      if (enabled()) void checkNow({ quiet: true });
    };
    const start = setTimeout(run, t.first);
    const timer = setInterval(run, t.every);
    return () => {
      clearTimeout(start);
      clearInterval(timer);
    };
  }

  return {
    getState: () => state,
    subscribe: (l: () => void) => {
      listeners.add(l);
      return () => listeners.delete(l);
    },
    checkNow,
    install,
    restart,
    schedule,
  };
}

/**
 * The File menu's "Update and Restart": restart if the update is in place, else find one and ask
 * before installing it. `showStatus` opens where checking, "up to date" and failures are written.
 */
export async function updateFromMenu(u: ReturnType<typeof createUpdater>, ui: { ask: () => void; showStatus: () => void; mayRestart: () => Promise<boolean> }) {
  const phase = () => u.getState().phase;
  if (phase() === "ready") return u.restart(ui.mayRestart);
  if (phase() === "available") return ui.ask();
  ui.showStatus();
  await u.checkNow();
  if (phase() === "available") ui.ask();
}

/** Updates cannot be installed into a build started with `pnpm tauri dev`: it is not an installed app. */
const DEV_REFUSAL = "This is a development build, so it cannot update itself. Install a release to try updating.";

export const updater = createUpdater({
  check: async () => {
    const u = await checkPlugin();
    if (!u) return null;
    const download = async (run: typeof u.download, progress: (done: number, total: number | null) => void) => {
      if (import.meta.env.DEV) throw new Error(DEV_REFUSAL);
      let done = 0;
      let total: number | null = null;
      await run.call(u, (e) => {
        if (e.event === "Started") total = e.data.contentLength ?? null;
        else if (e.event === "Progress") {
          done += e.data.chunkLength;
          progress(done, total);
        }
      });
    };
    const found = { version: u.version, notes: u.body ?? null };
    // On Windows the installer ends the app, so it must wait until losing what is open is agreed.
    if (!isWindows()) return { ...found, install: (progress) => download(u.downloadAndInstall, progress) };
    return {
      ...found,
      install: (progress) => download(u.download, progress),
      finish: async () => {
        // The installer's exit skips the app's own, so tunnels and dumps are stopped first.
        await api.stopLeftovers();
        await u.install();
      },
    };
  },
  relaunch,
});

export const useUpdate = (): UpdateState => useSyncExternalStore(updater.subscribe, updater.getState);

/** The version of the running app, for the Settings page. */
export const appVersion = () => getVersion();

/** Background checks run once shortly after start, then every six hours, while "check automatically" is on. */
export const FIRST_CHECK_MS = 10_000;
export const CHECK_EVERY_MS = 6 * 60 * 60 * 1000;
