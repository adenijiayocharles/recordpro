import type { Schema } from "./api";

/** An open data source. `id` is the handle the Rust side knows it by. */
export interface Conn {
  id: string;
  name: string;
  /** The file or "in memory", shown after the name in the header chip. */
  detail: string;
  version: string;
  schema: Schema;
}

export interface Tab {
  key: string;
  connId: string;
  table: string;
}

export interface Status {
  rows?: string;
  column?: string;
}
