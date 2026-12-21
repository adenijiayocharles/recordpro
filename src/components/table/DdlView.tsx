import { useEffect, useMemo, useState } from "react";
import { useLoad } from "@/lib/hooks/useLoad";
import { api, type DdlOptions } from "@/lib/api";
import { ddlHeader, tokenize } from "@/lib/db/schemaTools";
import type { Conn } from "@/lib/types";
import { Select } from "@/components/common/ui";

interface Props {
  conn: Conn;
  schema: string;
  table: string;
  reloads: number;
  /** The full text shown, or null while loading or on error: the toolbar copies and opens it. */
  onLoaded: (ddl: string | null) => void;
}

export function DdlView({ conn, schema, table, reloads, onLoaded }: Props) {
  const [options, setOptions] = useState<DdlOptions>({ indexes: true, comments: true, qualify: true, grants: false, fk_last: false });
  const driver = conn.config.driver;
  const mysql = driver === "mysql";
  const sqlite = driver === "sqlite";
  const postgres = driver === "postgres";

  const { data, error } = useLoad(
    async () => {
      const t = await api.tableDdl(conn.id, schema, table, options);
      const clock = new Date().toTimeString().slice(0, 5);
      return `${ddlHeader(schema, table, clock)}\n${t.trimEnd()}`;
    },
    `${conn.id}|${schema}|${table}|${reloads}|${options.indexes}|${options.comments}|${options.qualify}|${options.grants}|${options.fk_last}`,
  );
  const text = error ? null : data;
  useEffect(() => {
    onLoaded(text);
  }, [text, onLoaded]);

  const lines = useMemo(() => (text ?? "").split("\n"), [text]);

  const box = (key: keyof DdlOptions, label: string, disabled = false, why = "", note?: string) => (
    <label className={"ddl-opt" + (disabled ? " off" : "")} title={disabled ? why : note}>
      <input type="checkbox" checked={options[key]} disabled={disabled} onChange={(e) => setOptions((o) => ({ ...o, [key]: e.target.checked }))} />
      <span>{label}</span>
    </label>
  );

  return (
    <div className="ddl-layout">
      <div className="ddl-main">
        {error ? (
          <div className="grid-message error" role="alert">
            <strong>Could not generate the DDL</strong>
            <span>{error}</span>
          </div>
        ) : (
          <div className="ddl-code" role="region" aria-label={`DDL for ${table}`} tabIndex={0}>
            <div className="ln" aria-hidden="true">
              {lines.map((_, i) => (
                <div key={i}>{i + 1}</div>
              ))}
            </div>
            <div className="code">
              {text === null ? (
                <span className="dim">Generating…</span>
              ) : (
                lines.map((line, i) => (
                  <div key={i}>
                    {tokenize(line).map((t, j) => (
                      <span key={j} className={`tk-${t.kind}`}>
                        {t.text}
                      </span>
                    ))}
                    {line === "" && " "}
                  </div>
                ))
              )}
            </div>
          </div>
        )}
      </div>

      <aside className="ddl-aside" aria-label="DDL options">
        <span className="ddl-h">Include</span>
        {box("indexes", "Indexes", mysql, "MySQL writes indexes inside CREATE TABLE")}
        {box("comments", "Comments", mysql || sqlite, mysql ? "MySQL writes comments inside CREATE TABLE" : "SQLite has no comments")}
        {box("grants", "Grants and owner", sqlite, "SQLite has no users or privileges", mysql ? "MySQL tables have no owner, so only the grants are added" : undefined)}
        {box("qualify", "Qualify names with schema", sqlite, "SQLite names are not qualified")}
        <label className="ddl-sel">
          Statement order
          <Select
            value={options.fk_last ? "fk_last" : "inline"}
            disabled={!postgres}
            title={postgres ? undefined : "MySQL and SQLite write foreign keys inside CREATE TABLE"}
            onChange={(e) => setOptions((o) => ({ ...o, fk_last: e.target.value === "fk_last" }))}
          >
            <option value="inline">Table, then indexes</option>
            <option value="fk_last">Table, indexes, then foreign keys</option>
          </Select>
        </label>
      </aside>
    </div>
  );
}
