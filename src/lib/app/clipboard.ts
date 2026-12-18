/** Put text on the clipboard. False when the webview refuses (no permission, no clipboard), so callers can say so. */
export async function copyText(text: string): Promise<boolean> {
  try {
    if (!navigator.clipboard) return false;
    await navigator.clipboard.writeText(text);
    return true;
  } catch {
    return false;
  }
}
