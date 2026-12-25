import { useState } from "react";
import { CreateDialog } from "@/components/dialogs/CreateDialog";
import { TextInput } from "@/components/common/ui";
import { api } from "@/lib/api";
import type { Conn } from "@/lib/types";

interface Props {
  conn: Conn;
  schema: string;
  onClose: () => void;
  onCreated: (view: string) => void;
}

export function NewViewDialog({ conn, schema, onClose, onCreated }: Props) {
  const [name, setName] = useState("");
  const [query, setQuery] = useState("");
  const view = { name: name.trim(), query: query.trim() };
  return (
    <CreateDialog
      title={<>New view in {conn.config.driver === "sqlite" ? conn.config.name : schema}</>}
      noun="view"
      request={view.name && view.query ? JSON.stringify(view) : null}
      empty="Name the view and write its query to see the SQL."
      preview={() => api.previewNewView(conn.id, schema, view)}
      create={() => api.createView(conn.id, schema, view)}
      onClose={onClose}
      onCreated={() => onCreated(view.name)}
    >
      <label className="field">
        View name
        <TextInput type="text" className="mono" autoFocus value={name} onChange={(e) => setName(e.target.value)} placeholder="active_customers" />
      </label>
      <label className="field">
        Query
        <textarea className="mono" rows={8} spellCheck={false} autoCapitalize="off" autoCorrect="off" value={query} onChange={(e) => setQuery(e.target.value)} placeholder="SELECT …" />
      </label>
    </CreateDialog>
  );
}
