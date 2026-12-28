/** What differs between the systems the app runs on, as far as the window shows it. */
import { show } from "@/lib/app/keymap";

export const isWindows = () => typeof navigator !== "undefined" && navigator.platform.startsWith("Win");

/** Where saved passwords are kept. */
export const secretStore = () => (isWindows() ? "Windows Credential Manager" : "macOS Keychain");

/** A shortcut as this system writes it: "Mod-Enter" is ⌘↵, or Ctrl+↵ on Windows. */
export const keys = (binding: string) => show(binding, !isWindows());
