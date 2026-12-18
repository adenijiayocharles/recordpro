import { useCallback, useEffect, useRef, useState } from "react";

/**
 * A value that shows for a moment and then goes back to null: "Copied" on a button.
 * Its timer is cleared when the component goes away or when it is shown again.
 */
export function useFlash<T>(ms = 1500): [T | null, (value: T) => void] {
  const [value, setValue] = useState<T | null>(null);
  const timer = useRef<ReturnType<typeof setTimeout> | undefined>(undefined);
  useEffect(() => () => clearTimeout(timer.current), []);
  const flash = useCallback(
    (next: T) => {
      clearTimeout(timer.current);
      setValue(next);
      timer.current = setTimeout(() => setValue(null), ms);
    },
    [ms],
  );
  return [value, flash];
}
