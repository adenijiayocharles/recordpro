import { describe, expect, it } from "vitest";
import { parseConnectionUrl } from "@/lib/app/connectionUrl";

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
      driver: "postgres", host: "db.example.com", port: 22238, user: "app", password: "s3cret", database: "defaultdb", ssl: "require", authSource: null,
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
