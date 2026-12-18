import { useEffect, useLayoutEffect, useRef, useState } from "react";
import { errorMessage } from "@/lib/api";

export interface Loaded<T> {
  /** The last result. It stays while the next one loads, so a screen does not flash empty. */
  data: T | null;
  /** Why the latest load failed, or null. */
  error: string | null;
  loading: boolean;
}

/**
 * Run `load` whenever `key` changes and keep its result. Build the key from whatever the request
 * depends on (`${connId}|${table}|${reloads}`). An answer that arrives after the key has changed
 * again (or the component is gone) is ignored, so a slow earlier request never overwrites a newer
 * one. `load` may read anything from the render; only the key decides when it runs.
 */
export function useLoad<T>(load: () => Promise<T>, key: string): Loaded<T> {
  const [state, setState] = useState<Loaded<T>>({ data: null, error: null, loading: true });
  const latest = useRef(load);
  useLayoutEffect(() => {
    latest.current = load;
  });
  useEffect(() => {
    let current = true;
    setState((s) => ({ ...s, error: null, loading: true }));
    latest
      .current()
      .then((data) => current && setState({ data, error: null, loading: false }))
      .catch((e) => current && setState((s) => ({ ...s, error: errorMessage(e), loading: false })));
    return () => {
      current = false;
    };
  }, [key]);
  return state;
}
