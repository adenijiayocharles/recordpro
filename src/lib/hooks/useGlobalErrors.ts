import { useEffect } from "react";
import { errorMessage } from "@/lib/api";
import { logScreenError } from "@/lib/app/screenError";

/**
 * Anything that fails outside a component's own handling (a promise nobody caught, an error in an
 * event handler) is logged and passed to `report`, instead of vanishing.
 */
export function useGlobalErrors(report: (message: string) => void) {
  useEffect(() => {
    const onRejection = (e: PromiseRejectionEvent) => {
      e.preventDefault();
      console.error("RecordPro: unhandled rejection", e.reason);
      logScreenError("promise", e.reason);
      report(`Something went wrong: ${errorMessage(e.reason)}`);
    };
    const onError = (e: ErrorEvent) => {
      // Browsers raise this one when a resize is slower than a frame; it is harmless.
      if (e.message.startsWith("ResizeObserver loop")) return;
      console.error("RecordPro: unexpected error", e.error ?? e.message);
      logScreenError("event", e.error);
      report(`Unexpected error: ${e.message}`);
    };
    window.addEventListener("unhandledrejection", onRejection);
    window.addEventListener("error", onError);
    return () => {
      window.removeEventListener("unhandledrejection", onRejection);
      window.removeEventListener("error", onError);
    };
  }, [report]);
}
