import type { Driver, SslMode } from "@/lib/api";

/** What a connection URL says, ready to put in the connect dialog. The password is kept apart: it goes to the Keychain, never into the saved settings. */
export interface ParsedUrl {
  driver: Exclude<Driver, "sqlite">;
  host: string;
  port: number;
  user: string;
  password: string;
  database: string;
  /** Null when the URL does not ask for encryption either way. */
  ssl: SslMode | null;
  authSource: string | null;
}

export type UrlResult = { ok: true; value: ParsedUrl } | { ok: false; reason: string };

const SCHEMES: Record<string, { driver: ParsedUrl["driver"]; port: number; tls?: boolean }> = {
  postgres: { driver: "postgres", port: 5432 },
  postgresql: { driver: "postgres", port: 5432 },
  mysql: { driver: "mysql", port: 3306 },
  mariadb: { driver: "mysql", port: 3306 },
  mongodb: { driver: "mongodb", port: 27017 },
  redis: { driver: "redis", port: 6379 },
  rediss: { driver: "redis", port: 6379, tls: true },
};

const PG_MODES: Record<string, SslMode> = { disable: "disable", allow: "prefer", prefer: "prefer", require: "require", "verify-ca": "verify-ca", "verify-full": "verify-full" };
const MYSQL_MODES: Record<string, SslMode> = { disabled: "disable", preferred: "prefer", required: "require", verify_ca: "verify-ca", verify_identity: "verify-full" };
const TRUE = new Set(["true", "1", "yes", "required"]);

const decode = (s: string) => {
  try {
    return decodeURIComponent(s);
  } catch {
    return s;
  }
};

/**
 * Read a database URL such as `postgres://user:pass@host:5432/db?sslmode=require`. It never
 * connects and keeps nothing: the caller decides what to do with the result. Anything that is
 * not one of the supported schemes, or has several hosts, is refused with a reason.
 */
export function parseConnectionUrl(input: string): UrlResult {
  const text = input.trim();
  if (!text) return { ok: false, reason: "Paste a connection URL" };
  const scheme = /^([a-z][a-z0-9+.-]*):\/\//i.exec(text)?.[1].toLowerCase();
  if (!scheme) return { ok: false, reason: "A connection URL starts with postgres://, mysql://, mongodb:// or redis://" };
  if (text.length > 4000 || [...text].some((c) => c <= " " || c === "\u007f")) return { ok: false, reason: "That does not look like a connection URL" };
  if (scheme === "mongodb+srv") return { ok: false, reason: "mongodb+srv:// looks the servers up in DNS, which is not supported. Use a mongodb:// URL with the host and port." };
  const known = SCHEMES[scheme];
  if (!known) return { ok: false, reason: `${scheme}:// is not a supported database. Use postgres://, mysql://, mongodb:// or redis://.` };

  let url: URL;
  try {
    url = new URL(text);
  } catch {
    // The URL parser refuses a port above 65535 outright; say which part it was.
    const asked = /@[^/?#]*:(\d+)(?:[/?#]|$)/.exec(text)?.[1];
    if (asked !== undefined && Number(asked) > 65535) return { ok: false, reason: "The port must be between 1 and 65535" };
    return { ok: false, reason: "That URL could not be read. With several hosts, or a password containing @ or /, encode them (%40, %2F) or fill the fields in by hand." };
  }
  if (!url.hostname) return { ok: false, reason: "The URL has no host" };
  const port = url.port ? Number(url.port) : known.port;
  if (!Number.isInteger(port) || port < 1 || port > 65535) return { ok: false, reason: "The port must be between 1 and 65535" };

  const q = url.searchParams;
  let ssl: SslMode | null = known.tls ? "require" : null;
  if (known.driver === "postgres") ssl = PG_MODES[(q.get("sslmode") ?? "").toLowerCase()] ?? ssl;
  else if (known.driver === "mysql") ssl = MYSQL_MODES[(q.get("ssl-mode") ?? q.get("sslmode") ?? "").toLowerCase()] ?? (TRUE.has((q.get("ssl") ?? "").toLowerCase()) ? "require" : ssl);
  else if (known.driver === "mongodb" && (TRUE.has((q.get("tls") ?? "").toLowerCase()) || TRUE.has((q.get("ssl") ?? "").toLowerCase()))) ssl = "require";

  return {
    ok: true,
    value: {
      driver: known.driver,
      host: url.hostname.replace(/^\[|\]$/g, ""),
      port,
      user: decode(url.username),
      password: decode(url.password),
      database: decode(url.pathname.replace(/^\//, "")),
      ssl,
      authSource: known.driver === "mongodb" ? q.get("authSource") : null,
    },
  };
}
