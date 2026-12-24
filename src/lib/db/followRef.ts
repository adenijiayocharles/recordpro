import type { Cell, ColumnInfo, Driver, ForeignKey, SchemaInfo } from "@/lib/api";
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

export interface ReferencingRows {
  label: string;
  schema: string;
  table: string;
  filter: string;
}

/**
 * The other direction: for each foreign key that points at this table, where its rows are and the
 * WHERE text that picks the ones pointing at one row. `valueOf` reads that row by column name. A key
 * with an empty value, or from a table the explorer does not list, is left out.
 */
export function referencingRows(driver: Driver, referencedBy: ForeignKey[], schemas: SchemaInfo[], schema: string, valueOf: (column: string) => Cell | undefined): ReferencingRows[] {
  return referencedBy.flatMap((fk) => {
    const source = schemas.find((s) => s.name === fk.from_schema)?.tables.find((t) => t.name === fk.from_table);
    if (!source) return [];
    // The same matching as following a key, with the two ends swapped.
    const filter = referenceFilter(driver, { to_columns: fk.from_columns }, source.columns, fk.to_columns.map(valueOf));
    if (!filter) return [];
    const name = fk.from_schema === schema ? fk.from_table : `${fk.from_schema}.${fk.from_table}`;
    return [{ label: `${name} (${fk.from_columns.join(", ")})`, schema: fk.from_schema, table: fk.from_table, filter }];
  });
}
