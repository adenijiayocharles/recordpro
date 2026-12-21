import type { Driver } from "@/lib/api";

/**
 * What a type takes in brackets:
 * - `length`: a size that must be given (`varchar(255)`).
 * - `length_opt`: a size that may be left out (`char`, `char(8)`).
 * - `precision_opt`: fractional-second digits or bits, optional (`timestamp(3)`).
 * - `precision_scale`: `numeric(10,2)`; the scale only with a precision.
 */
export type Size = "none" | "length" | "length_opt" | "precision_opt" | "precision_scale";

export interface ColumnType {
  name: string;
  group: string;
  size: Size;
  /** Filled in when the type is chosen, so the usual size is one click away. */
  initial?: string;
  /** MySQL integer and fixed or floating types can be unsigned. */
  unsigned?: boolean;
}

const t = (group: string, name: string, size: Size = "none", extra: Partial<ColumnType> = {}): ColumnType => ({ name, group, size, ...extra });

const NUM = "Numbers";
const TXT = "Text";
const TIME = "Date and time";
const BIN = "Binary";
const OTHER = "Other";

const POSTGRES: ColumnType[] = [
  t(NUM, "smallint"),
  t(NUM, "integer"),
  t(NUM, "bigint"),
  t(NUM, "numeric", "precision_scale", { initial: "10" }),
  t(NUM, "real"),
  t(NUM, "double precision"),
  t(NUM, "smallserial"),
  t(NUM, "serial"),
  t(NUM, "bigserial"),
  t(NUM, "money"),
  t(TXT, "text"),
  t(TXT, "varchar", "length", { initial: "255" }),
  t(TXT, "char", "length_opt", { initial: "1" }),
  t(TXT, "name"),
  t(TIME, "timestamptz", "precision_opt"),
  t(TIME, "timestamp", "precision_opt"),
  t(TIME, "date"),
  t(TIME, "timetz", "precision_opt"),
  t(TIME, "time", "precision_opt"),
  t(TIME, "interval", "precision_opt"),
  t(OTHER, "boolean"),
  t(OTHER, "uuid"),
  t(OTHER, "json"),
  t(OTHER, "jsonb"),
  t(OTHER, "xml"),
  t(OTHER, "inet"),
  t(OTHER, "cidr"),
  t(OTHER, "macaddr"),
  t(OTHER, "macaddr8"),
  t(OTHER, "bit", "length_opt", { initial: "1" }),
  t(OTHER, "varbit", "length_opt"),
  t(OTHER, "tsvector"),
  t(OTHER, "tsquery"),
  t(OTHER, "int4range"),
  t(OTHER, "int8range"),
  t(OTHER, "numrange"),
  t(OTHER, "daterange"),
  t(OTHER, "tsrange"),
  t(OTHER, "tstzrange"),
  t(OTHER, "point"),
  t(OTHER, "line"),
  t(OTHER, "lseg"),
  t(OTHER, "box"),
  t(OTHER, "path"),
  t(OTHER, "polygon"),
  t(OTHER, "circle"),
  t(OTHER, "pg_lsn"),
  t(OTHER, "oid"),
  t(BIN, "bytea"),
];

const MYSQL: ColumnType[] = [
  t(NUM, "tinyint", "none", { unsigned: true }),
  t(NUM, "smallint", "none", { unsigned: true }),
  t(NUM, "mediumint", "none", { unsigned: true }),
  t(NUM, "int", "none", { unsigned: true }),
  t(NUM, "bigint", "none", { unsigned: true }),
  t(NUM, "decimal", "precision_scale", { initial: "10", unsigned: true }),
  t(NUM, "float", "none", { unsigned: true }),
  t(NUM, "double", "none", { unsigned: true }),
  t(NUM, "boolean"),
  t(NUM, "bit", "length_opt", { initial: "1" }),
  t(TXT, "varchar", "length", { initial: "255" }),
  t(TXT, "char", "length_opt", { initial: "1" }),
  t(TXT, "tinytext"),
  t(TXT, "text"),
  t(TXT, "mediumtext"),
  t(TXT, "longtext"),
  t(TIME, "datetime", "precision_opt"),
  t(TIME, "timestamp", "precision_opt"),
  t(TIME, "date"),
  t(TIME, "time", "precision_opt"),
  t(TIME, "year"),
  t(BIN, "varbinary", "length", { initial: "255" }),
  t(BIN, "binary", "length_opt", { initial: "16" }),
  t(BIN, "tinyblob"),
  t(BIN, "blob"),
  t(BIN, "mediumblob"),
  t(BIN, "longblob"),
  t(OTHER, "json"),
  t(OTHER, "geometry"),
  t(OTHER, "point"),
  t(OTHER, "linestring"),
  t(OTHER, "polygon"),
];

// SQLite keeps a value as it is given, whatever the name says; these are the names it
// maps to its five storage kinds, which a table definition can use.
const SQLITE: ColumnType[] = [
  t(NUM, "integer"),
  t(NUM, "int"),
  t(NUM, "bigint"),
  t(NUM, "real"),
  t(NUM, "double"),
  t(NUM, "float"),
  t(NUM, "numeric"),
  t(NUM, "decimal", "precision_scale", { initial: "10" }),
  t(NUM, "boolean"),
  t(TXT, "text"),
  t(TXT, "varchar", "length", { initial: "255" }),
  t(TXT, "char", "length_opt", { initial: "1" }),
  t(TXT, "clob"),
  t(TIME, "date"),
  t(TIME, "datetime"),
  t(TIME, "timestamp"),
  t(BIN, "blob"),
  t(OTHER, "json"),
];

const CATALOGUE: Record<Driver, ColumnType[]> = { postgres: POSTGRES, mysql: MYSQL, sqlite: SQLITE, mongodb: [], redis: [] };

/** Every type this kind of database offers, in the order the list shows them. */
export function typesFor(driver: Driver): ColumnType[] {
  return CATALOGUE[driver];
}

/** The type the list starts on. */
export function defaultType(driver: Driver): ColumnType | undefined {
  const list = CATALOGUE[driver];
  return list.find((x) => x.name === (driver === "postgres" ? "text" : driver === "mysql" ? "varchar" : "text")) ?? list[0];
}

export interface TypeChoice {
  type: ColumnType;
  /** Length, precision or digits, as typed. */
  a: string;
  /** Scale, as typed. */
  b: string;
  unsigned: boolean;
  /** PostgreSQL only: an array of this type. */
  array: boolean;
}

const digits = (s: string) => s.replace(/\D/g, "").replace(/^0+(?=\d)/, "");

/** The type as written in a column definition, such as `numeric(10,2)` or `bigint unsigned`. */
export function buildType({ type, a, b, unsigned, array }: TypeChoice): string {
  const first = digits(a);
  const second = digits(b);
  let out = type.name;
  if (type.size !== "none" && first) out += type.size === "precision_scale" && second ? `(${first},${second})` : `(${first})`;
  if (type.unsigned && unsigned) out += " unsigned";
  if (array) out += "[]";
  return out;
}

/** Whether the size part is complete: a required length must be given and be above zero. */
export function sizeProblem({ type, a, b }: Pick<TypeChoice, "type" | "a" | "b">): string | null {
  const first = digits(a);
  if (type.size === "length" && (!first || Number(first) < 1)) return "Give a length";
  if (type.size === "precision_scale" && !first && digits(b)) return "Give a precision before the scale";
  if (type.size === "precision_scale" && first && digits(b) && Number(digits(b)) > Number(first)) return "The scale cannot be larger than the precision";
  return null;
}
