import type { Change, Driver } from "@/lib/api";

export const INDEX_METHODS: Record<Driver, string[]> = {
  postgres: ["btree", "hash", "gin", "gist", "brin"],
  mysql: ["btree", "hash"],
  sqlite: ["btree"],
  mongodb: [],
  redis: [],
};

export function defaultIndexName(table: string, columns: string[]): string {
  return columns.length ? `${table}_${columns.join("_")}_idx` : "";
}

/** Names the table will have once these changes are applied, in order. */
export function columnsAfter(existing: string[], changes: Change[]): string[] {
  let cols = [...existing];
  for (const c of changes) {
    if (c.kind === "add_column") cols.push(c.name);
    else if (c.kind === "drop_column") cols = cols.filter((n) => n !== c.name);
    else if (c.kind === "rename_column") cols = cols.map((n) => (n === c.from ? c.to : n));
  }
  return cols;
}

export function summarize(change: Change): string {
  switch (change.kind) {
    case "add_column":
      return `Add column ${change.name} ${change.data_type}`;
    case "add_index":
      return `Add ${change.unique ? "unique " : ""}index ${change.name} on (${change.columns.join(", ")})`;
    case "drop_column":
      return `Drop column ${change.name}`;
    case "drop_index":
      return `Drop index ${change.name}`;
    case "rename_column":
      return `Rename column ${change.from} to ${change.to}`;
    case "change_type":
      return `Change ${change.name} to ${change.data_type}`;
    case "rename_table":
      return `Rename table to ${change.to}`;
    case "truncate_table":
      return "Truncate table";
    case "drop_table":
      return "Drop table";
  }
}

/** The label and colour of a change's badge in Review. */
export function badge(change: Change): { text: string; tone: "green" | "blue" | "red" | "amber" } {
  switch (change.kind) {
    case "add_column":
      return { text: "ADD COLUMN", tone: "green" };
    case "add_index":
      return { text: "CREATE INDEX", tone: "blue" };
    case "drop_column":
      return { text: "DROP COLUMN", tone: "red" };
    case "drop_index":
      return { text: "DROP INDEX", tone: "red" };
    case "rename_column":
      return { text: "RENAME", tone: "amber" };
    case "change_type":
      return { text: "CHANGE TYPE", tone: "amber" };
    case "rename_table":
      return { text: "RENAME TABLE", tone: "amber" };
    case "truncate_table":
      return { text: "TRUNCATE", tone: "red" };
    case "drop_table":
      return { text: "DROP TABLE", tone: "red" };
  }
}

export const FK_ACTIONS = ["NO ACTION", "RESTRICT", "CASCADE", "SET NULL", "SET DEFAULT"];
