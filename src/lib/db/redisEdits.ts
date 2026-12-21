import type { RedisEdit } from "@/lib/api";

/** A field of the add/change form. */
export interface FormField {
  name: string;
  label: string;
  value: string;
  multiline?: boolean;
  /** Shown but not editable, for the part of an entry that identifies it. */
  fixed?: boolean;
  note?: string;
  placeholder?: string;
}

/** The change that saves a form for this kind of key, or a message if the form is wrong. */
export const entryEdit = (kind: string, v: Record<string, string>, adding: boolean): RedisEdit | string => {
  switch (kind) {
    case "hash":
      return { op: "hash_set", field: v.field, value: v.value };
    case "list":
      return adding ? { op: "list_push", value: v.value } : { op: "list_set", index: Number(v.index), value: v.value };
    case "set":
      return { op: "set_add", member: v.member };
    default: {
      const score = Number(v.score);
      if (v.score.trim() === "" || !Number.isFinite(score)) return "A score must be a number";
      return { op: "z_add", member: v.member, score };
    }
  }
};

export const removeEdit = (kind: string, row: [string, string]): RedisEdit =>
  kind === "hash" ? { op: "hash_delete", field: row[0] } : kind === "set" ? { op: "set_remove", member: row[1] } : { op: "z_remove", member: row[0] };

export const entryFields = (kind: string, row?: [string, string]): FormField[] => {
  switch (kind) {
    case "hash":
      return [
        { name: "field", label: "Field", value: row?.[0] ?? "", fixed: !!row },
        { name: "value", label: "Value", value: row?.[1] ?? "", multiline: true },
      ];
    case "list":
      return row
        ? [
            { name: "index", label: "Index", value: row[0], fixed: true },
            { name: "value", label: "Value", value: row[1], multiline: true },
          ]
        : [{ name: "value", label: "Value to add at the end", value: "", multiline: true }];
    case "set":
      return [{ name: "member", label: "Member", value: "" }];
    default:
      return [
        { name: "member", label: "Member", value: row?.[0] ?? "", fixed: !!row },
        { name: "score", label: "Score", value: row?.[1] ?? "", note: "A number, such as 12 or 3.5." },
      ];
  }
};
