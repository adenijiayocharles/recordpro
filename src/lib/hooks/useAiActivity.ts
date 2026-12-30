import { useEffect, useState } from "react";
import { listen } from "@tauri-apps/api/event";
import { api, type AiState } from "@/lib/api";

const NOTHING: AiState = { stopped: false, waiting: [], activity: [] };

/** What AI assistants are doing, read again each time the app says it changed. */
export function useAiActivity(): AiState {
  const [state, setState] = useState<AiState>(NOTHING);
  useEffect(() => {
    let off: (() => void) | undefined;
    let gone = false;
    let asked = 0;
    const read = async () => {
      const mine = ++asked;
      try {
        const next = await api.aiState();
        // An older answer must not replace a newer one.
        if (!gone && mine === asked) setState(next);
      } catch {
        // Not running inside the desktop shell.
      }
    };
    void (async () => {
      try {
        const un = await listen("ai-changed", () => void read());
        if (gone) un();
        else off = un;
      } catch {
        // Not running inside the desktop shell.
      }
      await read();
    })();
    return () => {
      gone = true;
      off?.();
    };
  }, []);
  return state;
}
