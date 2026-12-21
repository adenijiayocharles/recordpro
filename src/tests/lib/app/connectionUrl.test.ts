import { describe, expect, it } from "vitest";
import { PASSWORD_MASK, buildConnectionUrl, parseConnectionUrl } from "@/lib/app/connectionUrl";
import { blankConfig } from "@/lib/api";

const ok = (s: string) => {
  const r = parseConnectionUrl(s);
  if (!r.ok) throw new Error(r.reason);
  return r.value;
};
const bad = (s: string) => {
  const r = parseConnectionUrl(s);
  if (r.ok) throw new Error("expected a refusal");
  return r.reason;
};

describe("parseConnectionUrl", () => {
  it("reads a PostgreSQL URL with sslmode", () => {
    expect(ok("postgres://app:s3cret@db.example.com:22238/defaultdb?sslmode=require")).toEqual({
      driver: "postgres", host: "db.example.com", port: 22238, user: "app", password: "s3cret", database: "defaultdb", ssl: "require", sslGeneric: false, authSource: null,
    });
  });
  it("uses the default port, and postgresql:// works too", () => {
    expect(ok("postgresql://u:p@host/db")).toMatchObject({ driver: "postgres", port: 5432, ssl: null });
  });
  it("decodes encoded characters in the user and password", () => {
    const v = ok("postgres://us%40er:p%40ss%2Fw%3Aord@h:5432/d%20b");
    expect(v).toMatchObject({ user: "us@er", password: "p@ss/w:ord", database: "d b" });
  });
  it("reads MySQL's ssl-mode", () => {
    expect(ok("mysql://root:pw@h:3306/shop?ssl-mode=VERIFY_IDENTITY")).toMatchObject({ driver: "mysql", ssl: "verify-full" });
    expect(ok("mysql://root@h/shop?ssl-mode=REQUIRED").ssl).toBe("require");
  });
  it("reads MongoDB's tls and authSource, and Redis's rediss", () => {
    expect(ok("mongodb://u:p@h:27017/app?authSource=admin&tls=true")).toMatchObject({ driver: "mongodb", ssl: "require", authSource: "admin" });
    expect(ok("rediss://:pw@h:6380/2")).toMatchObject({ driver: "redis", ssl: "require", port: 6380, user: "", password: "pw", database: "2" });
  });
  it("marks a URL that only says TLS as generic, and one that names a mode as explicit", () => {
    expect(ok("rediss://:pw@h:6380/2").sslGeneric).toBe(true);
    expect(ok("mongodb://u:p@h/app?tls=true").sslGeneric).toBe(true);
    expect(ok("mysql://u:p@h/d?ssl=true").sslGeneric).toBe(true);
    expect(ok("mysql://u:p@h/d?ssl-mode=REQUIRED").sslGeneric).toBe(false);
    expect(ok("postgres://u:p@h/d?sslmode=require").sslGeneric).toBe(false);
    expect(ok("postgres://u:p@h/d").sslGeneric).toBe(false);
  });
  it("copes with an IPv6 host and a missing database", () => {
    expect(ok("postgres://u:p@[::1]:5432")).toMatchObject({ host: "::1", database: "" });
  });
  it("refuses what it cannot use, with a reason", () => {
    expect(bad("")).toContain("Paste");
    expect(bad("host=localhost port=5432")).toContain("starts with");
    expect(bad("mongodb+srv://u:p@cluster.example.com/db")).toContain("DNS");
    expect(bad("ftp://u:p@h/db")).toContain("not a supported");
    expect(bad("postgres://u:p@h:99999/db")).toContain("port");
    expect(bad("postgres://u:p@h/db name")).toContain("does not look");
    expect(bad("postgres://u:p@/db")).toBeTruthy();
  });
});

describe("buildConnectionUrl", () => {
  const cfg = (driver: "postgres" | "mysql" | "mongodb" | "redis" | "sqlite", over: object = {}) => ({ ...blankConfig(driver), host: "db.example.com", port: 5432, user: "app", database: "d b", ...over });
  it("writes a URL that reads back to the same settings", () => {
    const c = cfg("postgres", { ssl: { enabled: true, mode: "require", ca_cert: null, client_cert: null, client_key: null } });
    const url = buildConnectionUrl(c, "p@ss/w")!;
    expect(url).toBe("postgresql://app:p%40ss%2Fw@db.example.com:5432/d%20b?sslmode=require");
    expect(ok(url)).toMatchObject({ host: "db.example.com", port: 5432, user: "app", password: "p@ss/w", database: "d b", ssl: "require" });
  });
  it("shows the mask for a hidden password, and none when there is no password", () => {
    expect(buildConnectionUrl(cfg("postgres"), PASSWORD_MASK)).toContain(`app:${PASSWORD_MASK}@`);
    expect(buildConnectionUrl(cfg("postgres"), "")).toContain("://app@db.example.com");
    expect(ok(buildConnectionUrl(cfg("postgres"), PASSWORD_MASK)!).password).toBe(PASSWORD_MASK);
  });
  it("uses each database's own SSL words, and none for SQLite", () => {
    const on = { ssl: { enabled: true, mode: "verify-full", ca_cert: null, client_cert: null, client_key: null } };
    expect(buildConnectionUrl(cfg("mysql", on), "")).toContain("ssl-mode=VERIFY_IDENTITY");
    expect(buildConnectionUrl(cfg("redis", on), "")).toMatch(/^rediss:/);
    expect(buildConnectionUrl(cfg("sqlite"), "")).toBeNull();
  });
});
