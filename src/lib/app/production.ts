/**
 * A data source marked Production asks before anything that changes it. Writes
 * go through `guard`, which waits for a yes from the window (App registers the
 * dialog). SQL and Redis console commands are checked by the backend instead,
 * because it can tell a read from a write there.
 */
const marked = new Map<string, boolean>();
let asker: ((what: string) => Promise<boolean>) | null = null;

export function markProduction(connId: string, production: boolean) {
  marked.set(connId, production);
}

export function setProductionAsker(fn: ((what: string) => Promise<boolean>) | null) {
  asker = fn;
}

export const CANCELLED = "Cancelled. Nothing was changed.";

/** Resolves when the write may go ahead, and throws if the person says no.
 *  The answer is whether they were asked and said yes, for the backend. */
export async function guard(connId: string, what: string): Promise<boolean> {
  if (!marked.get(connId)) return false;
  // Without a window to ask, a production source is never changed.
  if (!asker || !(await asker(what))) throw new Error(CANCELLED);
  return true;
}
