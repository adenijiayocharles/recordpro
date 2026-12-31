import type { RoutineKind } from "@/lib/api";

/** What a new routine's tab starts with. */
export function routineTemplate(kind: RoutineKind): string {
  return kind === "procedure"
    ? "CREATE PROCEDURE new_procedure()\nBEGIN\n  SELECT 1;\nEND"
    : "CREATE FUNCTION new_function(n INT)\nRETURNS INT\nDETERMINISTIC\nBEGIN\n  RETURN n;\nEND";
}

export const routineKey = (connId: string, schema: string, kind: RoutineKind, name: string) => `routine:${connId}/${schema}/${kind}/${name}`;
