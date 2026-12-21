import { defineConfig } from "vite";
import react from "@vitejs/plugin-react";
// @ts-expect-error type error without @types/node package
import process from "node:process";
// @ts-expect-error type error without @types/node package
import { readFileSync } from "node:fs";
const host = process.env.TAURI_DEV_HOST;

/** The database client versions the app was built with, read from Cargo.lock so the Drivers page cannot go stale. */
function driverVersions(): Record<string, string> {
  const wanted = { SQLite: "sqlx-sqlite", PostgreSQL: "sqlx-postgres", MySQL: "sqlx-mysql", MongoDB: "mongodb", Redis: "redis" };
  let lock = "";
  try {
    lock = readFileSync("src-tauri/Cargo.lock", "utf8");
  } catch {
    // Without the lock file the page shows "built in" and no number.
  }
  const out: Record<string, string> = {};
  for (const [label, crate] of Object.entries(wanted)) {
    const m = new RegExp(`name = "${crate}"\\nversion = "([^"]+)"`).exec(lock);
    if (m) out[label] = m[1];
  }
  return out;
}

// https://vite.dev/config/
export default defineConfig(() => ({
  plugins: [react()],
  // `@/lib/api` means `src/lib/api`, from any folder (tsconfig.json has the same alias for the type checker).
  resolve: { alias: { "@": decodeURIComponent(new URL("./src", import.meta.url).pathname) } },
  define: { __DRIVERS__: JSON.stringify(driverVersions()) },

  // Vite options tailored for Tauri development and only applied in `tauri dev` or `tauri build`
  //
  // 1. prevent Vite from obscuring rust errors
  clearScreen: false,
  // 2. tauri expects a fixed port, fail if that port is not available
  server: {
    port: 1420,
    strictPort: true,
    host: host || false,
    hmr: host
      ? {
          protocol: "ws",
          host,
          port: 1421,
        }
      : undefined,
    watch: {
      // 3. tell Vite to ignore watching `src-tauri`
      ignored: ["**/src-tauri/**"],
    },
  },
}));
