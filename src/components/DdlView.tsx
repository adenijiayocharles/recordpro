import { useEffect, useMemo, useState } from "react";
import { api, errorMessage, type DdlOptions } from "../lib/api";
import { ddlHeader, tokenize } from "../lib/schemaTools";
import type { Conn } from "../lib/types";
import { Select } from "./ui";

interface Props {
  conn: Conn;
  schema: string;
  table: string;
  reloads: number;
  /** The full text shown, or null while loading or on error: the toolbar copies and opens it. */
  onLoaded: (ddl: string | null) => void;
}

const DIALECT: Record<string, string> = { postgres: "PostgreSQL", mysql: "MySQL", sqlite: "SQLite" };

export function DdlView({ conn, schema, table, reloads, onLoaded }: Props) {
  const [options, setOptions] = useState<DdlOptions>({ indexes: true, comments: true, qualify: true });
  const [text, setText] = useState<string | null>(null);
  const [error, setError] = useState<string | null>(null);
  const driver = conn.config.driver;
  const mysql = driver === "mysql";
  const sqlite = driver === "sqlite";

  useEffect(() => {
    let current = true;
    setError(null);
    api
      .tableDdl(conn.id, schema, table, options)
      .then((t) => {
        if (!current) return;
        const clock = new Date().toTimeString().slice(0, 5);
        const full = `${ddlHeader(schema, table, clock)}\n${t.trimEnd()}`;
        setText(full);
        onLoaded(full);
      })
      .catch((e) => {
        if (!current) return;
        setError(errorMessage(e));
        setText(null);
        onLoaded(null);
      });
    return () => {
      current = false;
    };
  }, [conn.id, schema, table, options, reloads, onLoaded]);

  const lines = useMemo(() => (text ?? "").split("\n"), [text]);

  const box = (key: keyof DdlOptions, label: string, disabled = false, why = "") => (
    <label className={"ddl-opt" + (disabled ? " off" : "")} title={disabled ? why : undefined}>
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
        <label className="ddl-opt off" title="Grants and owner are not read yet">
          <input type="checkbox" disabled />
          <span>Grants and owner</span>
        </label>
        {box("qualify", "Qualify names with schema", sqlite, "SQLite names are not qualified")}
        <label className="ddl-sel">
          Dialect
          <Select disabled title="The DDL is written in the connected database's own dialect">
            <option>{DIALECT[driver] ?? driver}</option>
          </Select>
        </label>
        <label className="ddl-sel">
          Statement order
          <Select disabled title="Other orders are not built yet">
            <option>Table, then indexes</option>
          </Select>
        </label>
      </aside>
    </div>
  );
}
