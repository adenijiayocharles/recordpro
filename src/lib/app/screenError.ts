import { api } from "@/lib/api";

/**
 * Note an error the window caught in `errors.log`. Only its kind and where it was thrown are
 * sent: a message can quote a value from the data being looked at.
 */
export function logScreenError(source: "draw" | "event" | "promise", error: unknown) {
  const e = (typeof error === "object" && error !== null ? error : {}) as { name?: string; code?: string; stack?: string };
  // A stack may start with the message, so only a whole frame line says where: "at …:1:2" (V8)
  // or "name@…:1:2" with no spaces (WebKit, the app's own window).
  const frame = e.stack?.split("\n").find((line) => /^\s*at .*:\d+:\d+\)?$|^\S*@\S+:\d+:\d+$/.test(line));
  const place = frame?.match(/([^/\\()\s@]+:\d+:\d+)\)?\s*$/)?.[1] ?? "";
  // Noting a failure must not raise another.
  api.logScreenError(source, e.code ?? e.name ?? "Error", place).catch(() => {});
}
