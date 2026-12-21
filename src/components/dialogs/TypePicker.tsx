import { useEffect, useLayoutEffect, useRef, useState } from "react";
import type { Driver } from "@/lib/api";
import { buildType, defaultType, sizeProblem, typesFor, type ColumnType } from "@/lib/db/columnTypes";
import { Select, TextInput } from "@/components/common/ui";

interface Props {
  driver: Driver;
  /** Types this database defines itself, offered after the built-in ones. */
  custom: string[];
  /** The type as written in a column definition, and why it is not complete yet (or null). */
  onChange: (type: string, problem: string | null) => void;
}

const OTHER = "other";

/** Choose a column type from the database's own list, with its length or precision where it takes one. */
export function TypePicker({ driver, custom, onChange }: Props) {
  const list = typesFor(driver);
  const first = defaultType(driver);
  const [sel, setSel] = useState(first ? `b:${first.name}` : OTHER);
  const [a, setA] = useState(first?.initial ?? "");
  const [b, setB] = useState("");
  const [unsigned, setUnsigned] = useState(false);
  const [array, setArray] = useState(false);
  const [text, setText] = useState("");

  const builtin: ColumnType | undefined = sel.startsWith("b:") ? list.find((x) => x.name === sel.slice(2)) : undefined;
  let value: string;
  let problem: string | null = null;
  if (builtin) {
    value = buildType({ type: builtin, a, b, unsigned, array });
    problem = sizeProblem({ type: builtin, a, b });
  } else if (sel.startsWith("c:")) {
    value = sel.slice(2) + (array ? "[]" : "");
  } else {
    value = text.trim();
    if (!value) problem = "Write the type";
  }

  // The parent's callback may change on every render; only a changed type is reported.
  const report = useRef(onChange);
  useLayoutEffect(() => {
    report.current = onChange;
  });
  useEffect(() => report.current(value, problem), [value, problem]);

  const groups = [...new Set(list.map((x) => x.group))];
  const choose = (v: string) => {
    setSel(v);
    const t = v.startsWith("b:") ? list.find((x) => x.name === v.slice(2)) : undefined;
    setA(t?.initial ?? "");
    setB("");
    setUnsigned(false);
  };
  const num = (v: string, set: (s: string) => void) => set(v.replace(/\D/g, "").slice(0, 5));

  return (
    <>
      <div className="field-grid two">
        <label className="field">
          Type
          <Select value={sel} onChange={(e) => choose(e.target.value)} className="mono">
            {groups.map((g) => (
              <optgroup key={g} label={g}>
                {list
                  .filter((x) => x.group === g)
                  .map((x) => (
                    <option key={x.name} value={`b:${x.name}`}>
                      {x.name}
                    </option>
                  ))}
              </optgroup>
            ))}
            {custom.length > 0 && (
              <optgroup label="Defined in this database">
                {custom.map((x) => (
                  <option key={x} value={`c:${x}`}>
                    {x}
                  </option>
                ))}
              </optgroup>
            )}
            <option value={OTHER}>Other…</option>
          </Select>
        </label>
        {sel === OTHER ? (
          <label className="field">
            Type name
            <TextInput type="text" className="mono" autoFocus value={text} onChange={(e) => setText(e.target.value)} placeholder="varchar(64)" />
          </label>
        ) : builtin && builtin.size !== "none" ? (
          <div className={builtin.size === "precision_scale" ? "field-grid two" : undefined}>
            <label className="field">
              {builtin.size === "length" || builtin.size === "length_opt" ? "Length" : "Precision"}
              <TextInput
                type="text"
                inputMode="numeric"
                className="mono"
                value={a}
                onChange={(e) => num(e.target.value, setA)}
                placeholder={builtin.size === "length" ? "required" : "optional"}
                aria-invalid={problem === "Give a length" || undefined}
              />
            </label>
            {builtin.size === "precision_scale" && (
              <label className="field">
                Scale
                <TextInput type="text" inputMode="numeric" className="mono" value={b} onChange={(e) => num(e.target.value, setB)} placeholder="optional" disabled={!a} />
              </label>
            )}
          </div>
        ) : (
          <div />
        )}
      </div>
      {(builtin?.unsigned || driver === "postgres") && sel !== OTHER && (
        <div className="set-checks">
          {builtin?.unsigned && (
            <label className="check">
              <input type="checkbox" checked={unsigned} onChange={(e) => setUnsigned(e.target.checked)} />
              Unsigned
            </label>
          )}
          {driver === "postgres" && (
            <label className="check">
              <input type="checkbox" checked={array} onChange={(e) => setArray(e.target.checked)} />
              Array
            </label>
          )}
        </div>
      )}
      {problem && sel !== OTHER && <span className="field-note" role="status">{problem}</span>}
    </>
  );
}
