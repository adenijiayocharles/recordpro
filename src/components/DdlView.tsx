import { useEffect, useMemo, useState } from "react";
import { api, errorMessage, type DdlOptions } from "../lib/api";
import { tokenize } from "../lib/schemaTools";
import type { Conn } from "../lib/types";

interface Props {
  conn: Conn;
  schema: string;
  table: string;
  reloads: number;
  onOpenInEditor: (sql: string) => void;
  onLoaded: (lines: number | null) => void;
}

export function DdlView({ conn, schema, table, reloads, onOpenInEditor, onLoaded }: Props) {
  const [options, setOptions] = useState<DdlOptions>({ indexes: true, comments: true, qualify: true });
  const [ddl, setDdl] = useState<string | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [copied, setCopied] = useState(false);
  const mysql = conn.config.driver === "mysql";
  const sqlite = conn.config.driver === "sqlite";

  useEffect(() => {
    let current = true;
    setError(null);
    api
      .tableDdl(conn.id, schema, table, options)
      .then((t) => {
        if (!current) return;
        setDdl(t);
        onLoaded(t.trimEnd().split("\n").length);
      })
      .catch((e) => {
        if (!current) return;
        setError(errorMessage(e));
        onLoaded(null);
      });
    return () => {
      current = false;
    };
  }, [conn.id, schema, table, options, reloads, onLoaded]);

  const lines = useMemo(() => (ddl ?? "").trimEnd().split("\n"), [ddl]);

  const copy = async () => {
    if (!ddl) return;
    try {
      await navigator.clipboard.writeText(ddl);
      setCopied(true);
      setTimeout(() => setCopied(false), 1500);
    } catch {
      setError("The clipboard is not available here.");
    }
  };

  const toggle = (key: keyof DdlOptions, label: string, disabled = false, why = "") => (
    <label className={"check" + (disabled ? " off" : "")} title={disabled ? why : undefined}>
      <input type="checkbox" checked={options[key]} disabled={disabled} onChange={(e) => setOptions((o) => ({ ...o, [key]: e.target.checked }))} />
      {label}
    </label>
  );

  return (
    <div className="ddl-view">
      <div className="ddl-bar">
        <button type="button" className="btn small" onClick={copy} disabled={!ddl}>
          {copied ? "Copied" : "Copy"}
        </button>
        <button type="button" className="btn small" disabled title="Saving to a file arrives with Export">
          Save as .sql
        </button>
        <button type="button" className="btn small" disabled={!ddl} onClick={() => ddl && onOpenInEditor(ddl)}>
          Open in editor
        </button>
        <div className="grow" />
        <span className="dim small-text">Include</span>
        {toggle("indexes", "Indexes", mysql, "MySQL writes indexes inside CREATE TABLE")}
        {toggle("comments", "Comments", mysql || sqlite, mysql ? "MySQL writes comments inside CREATE TABLE" : "SQLite has no comments")}
        {toggle("qualify", "Qualify names", sqlite, "SQLite names are not qualified")}
      </div>
      {error ? (
        <div className="grid-message error" role="alert">
          <strong>Could not generate the DDL</strong>
          <span>{error}</span>
        </div>
      ) : (
        <pre className="ddl-code" aria-label={`DDL for ${table}`} tabIndex={0}>
          {ddl === null ? (
            <span className="dim">Generating…</span>
          ) : (
            lines.map((line, i) => (
              <div key={i} className="ddl-line">
                <span className="ln" aria-hidden="true">
                  {i + 1}
                </span>
                <span className="code">
                  {tokenize(line).map((t, j) => (
                    <span key={j} className={`tk-${t.kind}`}>
                      {t.text}
                    </span>
                  ))}
                </span>
              </div>
            ))
          )}
        </pre>
      )}
    </div>
  );
}
