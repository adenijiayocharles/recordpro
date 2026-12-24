import { useState } from "react";
import { CreateDialog } from "@/components/dialogs/CreateDialog";
import { TextInput } from "@/components/common/ui";
import { api } from "@/lib/api";
import { useLoad } from "@/lib/hooks/useLoad";
import type { Conn } from "@/lib/types";

/** A PostgreSQL schema, or a MySQL database with its character set and collation. */
export function NewSchemaDialog({ conn, onClose, onCreated }: { conn: Conn; onClose: () => void; onCreated: () => void }) {
  const mysql = conn.config.driver === "mysql";
  const noun = mysql ? "database" : "schema";
  const [name, setName] = useState("");
  // Blank leaves the choice to the server.
  const [charset, setCharset] = useState("");
  const [collation, setCollation] = useState("");
  const schema = name.trim();
  const encoding = { charset: charset || null, collation: collation || null };
  const charsets = useLoad(() => (mysql ? api.listCharsets(conn.id) : Promise.resolve([])), conn.id);
  const chosen = charsets.data?.find((c) => c.name === charset);
  return (
    <CreateDialog
      title={<>New {noun} in {conn.config.name}</>}
      noun={noun}
      request={schema ? JSON.stringify([schema, encoding]) : null}
      empty={`Name the ${noun} to see the SQL.`}
      preview={() => api.previewNewSchema(conn.id, schema, encoding)}
      create={() => api.createSchema(conn.id, schema, encoding)}
      onClose={onClose}
      onCreated={onCreated}
    >
      <label className="field">
        {mysql ? "Database name" : "Schema name"}
        <TextInput type="text" className="mono" autoFocus value={name} onChange={(e) => setName(e.target.value)} placeholder="reporting" />
      </label>
      {mysql && (
        <>
          <label className="field">
            Character set
            <select
              value={charset}
              onChange={(e) => {
                setCharset(e.target.value);
                setCollation("");
              }}
            >
              <option value="">Server default</option>
              {charsets.data?.map((c) => (
                <option key={c.name} value={c.name}>
                  {c.name}
                </option>
              ))}
            </select>
          </label>
          <label className="field">
            Collation
            <select value={collation} disabled={!chosen} onChange={(e) => setCollation(e.target.value)}>
              <option value="">{chosen ? `Default (${chosen.default_collation})` : "Default for the character set"}</option>
              {chosen?.collations.map((c) => (
                <option key={c} value={c}>
                  {c}
                </option>
              ))}
            </select>
          </label>
          {charsets.error && <div className="field-note">The server's character sets could not be read: {charsets.error}</div>}
        </>
      )}
    </CreateDialog>
  );
}
