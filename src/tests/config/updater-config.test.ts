import { describe, expect, it } from "vitest";
import confText from "../../../src-tauri/tauri.conf.json?raw";
import capsText from "../../../src-tauri/capabilities/default.json?raw";

const conf = JSON.parse(confText);
const caps = JSON.parse(capsText);

describe("updater config", () => {
  it("builds update bundles", () => {
    expect(conf.bundle.createUpdaterArtifacts).toBe(true);
  });
  it("carries a public key, which is what installed apps verify updates against", () => {
    expect(atob(conf.plugins.updater.pubkey)).toMatch(/^untrusted comment: minisign public key/);
  });
  it("reads latest.json over https from this repo's releases", () => {
    expect(conf.plugins.updater.endpoints).toEqual([
      "https://github.com/adenijiayocharles/recordpro/releases/latest/download/latest.json",
    ]);
  });
  it("lets the window check, install and restart, and nothing broader", () => {
    expect(caps.permissions).toEqual(
      expect.arrayContaining(["updater:allow-check", "updater:allow-download-and-install", "process:allow-restart"]),
    );
    expect(caps.permissions).not.toContain("updater:default");
    expect(caps.permissions).not.toContain("process:default");
  });
});
