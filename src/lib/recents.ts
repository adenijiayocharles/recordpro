import { useCallback, useState } from "react";

/**
 * Recently opened SQLite files. Only a name and a file path, never a secret, so
 * localStorage is fine for now. Connections with passwords (phase 2 onwards)
 * must not be stored here: those go through the Rust side and the Keychain.
 */
export interface Recent {
  name: string;
  path: string;
}

const KEY = "recordpro.recent";
const MAX = 8;

function load(): Recent[] {
  try {
    const parsed = JSON.parse(localStorage.getItem(KEY) ?? "[]");
    return Array.isArray(parsed)
      ? parsed.filter((r) => typeof r?.name === "string" && typeof r?.path === "string")
      : [];
  } catch {
    return [];
  }
}

export function useRecents() {
  const [recents, setRecents] = useState<Recent[]>(load);

  const remember = useCallback((entry: Recent) => {
    setRecents((current) => {
      const next = [entry, ...current.filter((r) => r.path !== entry.path)].slice(0, MAX);
      localStorage.setItem(KEY, JSON.stringify(next));
      return next;
    });
  }, []);

  const forget = useCallback((path: string) => {
    setRecents((current) => {
      const next = current.filter((r) => r.path !== path);
      localStorage.setItem(KEY, JSON.stringify(next));
      return next;
    });
  }, []);

  return { recents, remember, forget };
}
