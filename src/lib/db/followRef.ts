import type { Cell, ColumnInfo, Driver, ForeignKey } from "@/lib/api";
import { quickCondition } from "@/lib/db/quickFilter";

/**
 * The WHERE text that finds the row a foreign key points at, from the values in the row that holds
 * it: `"id" = 7`, or one condition per column for a key with several. Null when a value is empty,
 * because NULL points at nothing. `targetColumns` lets numbers go in bare and text in quotes.
 */
export function referenceFilter(driver: Driver, fk: Pick<ForeignKey, "to_columns">, targetColumns: Pick<ColumnInfo, "name" | "data_type">[], values: (Cell | undefined)[]): string | null {
  if (fk.to_columns.length === 0 || values.length !== fk.to_columns.length) return null;
  const parts: string[] = [];
  for (let i = 0; i < fk.to_columns.length; i++) {
    const v = values[i];
    if (v === null || v === undefined) return null;
    const name = fk.to_columns[i];
    const column = targetColumns.find((c) => c.name === name) ?? { name, data_type: "" };
    parts.push(quickCondition(driver, column, "eq", v));
  }
  return parts.join(" AND ");
}
