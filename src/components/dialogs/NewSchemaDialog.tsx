import { useState } from "react";
import { CreateDialog } from "@/components/dialogs/CreateDialog";
import { TextInput } from "@/components/common/ui";
import { api } from "@/lib/api";
import type { Conn } from "@/lib/types";

export function NewSchemaDialog({ conn, onClose, onCreated }: { conn: Conn; onClose: () => void; onCreated: () => void }) {
  const [name, setName] = useState("");
  const schema = name.trim();
  return (
    <CreateDialog
      title={<>New schema in {conn.config.name}</>}
      noun="schema"
      request={schema || null}
      empty="Name the schema to see the SQL."
      preview={() => api.previewNewSchema(conn.id, schema)}
      create={() => api.createSchema(conn.id, schema)}
      onClose={onClose}
      onCreated={onCreated}
    >
      <label className="field">
        Schema name
        <TextInput type="text" className="mono" autoFocus value={name} onChange={(e) => setName(e.target.value)} placeholder="reporting" />
      </label>
    </CreateDialog>
  );
}
