import { describe, expect, it } from "vitest";
import manifest from "../../package.json?raw";
import crate from "../../src-tauri/Cargo.toml?raw";
import notices from "../../THIRD_PARTY_NOTICES.txt?raw";

// Run `node scripts/third-party-notices.mjs` after adding or updating a dependency.
describe("third-party notices", () => {
  it("name every package the window is built from", () => {
    for (const name of Object.keys(JSON.parse(manifest).dependencies)) expect(notices, name).toContain(`${name} `);
  });

  it("name every crate the app is built from, and the icons copied into it", () => {
    const table = crate.split("\n[dependencies]\n")[1].split("\n[")[0];
    const names = [...table.matchAll(/^([A-Za-z0-9_-]+)\s*=/gm)].map((m) => m[1]);
    expect(names.length).toBeGreaterThan(10);
    for (const name of [...names, "Simple Icons"]) expect(notices, name).toContain(`${name} `);
  });
});
