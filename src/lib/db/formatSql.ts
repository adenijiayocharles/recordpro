import type { Driver } from "@/lib/api";

/** Text longer than this is not formatted: it is slow and nobody reads it. */
export const MAX_FORMAT_CHARS = 500_000;

export interface FormatOptions {
  driver: Driver;
  upper: boolean;
  /** Spaces per level, or "tab". */
  indent: number | "tab";
}

const LANGUAGE = { postgres: "postgresql", mysql: "mysql", sqlite: "sqlite", mongodb: "sql", redis: "sql" } as const;

/**
 * Lays SQL out one clause per line with indented lists. The library is loaded
 * the first time it is used, so opening the app does not pay for it. It throws
 * with a short message when the text is too long or cannot be read as SQL; the
 * editor then leaves the text as it was.
 */
export async function formatSql(text: string, o: FormatOptions): Promise<string> {
  if (text.length > MAX_FORMAT_CHARS) throw new Error("That is too much text to format. Select a smaller part.");
  const { format } = await import("sql-formatter");
  try {
    return format(text, {
      language: LANGUAGE[o.driver],
      keywordCase: o.upper ? "upper" : "lower",
      useTabs: o.indent === "tab",
      tabWidth: o.indent === "tab" ? 4 : o.indent,
      linesBetweenQueries: 1,
    });
  } catch (e) {
    const detail = e instanceof Error ? e.message.split("\n")[0] : "";
    throw Object.assign(new Error(`Could not format this SQL${detail ? `: ${detail}` : ""}`), { cause: e });
  }
}
