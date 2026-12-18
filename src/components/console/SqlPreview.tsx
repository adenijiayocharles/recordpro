import { tokenize } from "@/lib/db/schemaTools";

interface Props {
  statements: string[];
  problem?: string | null;
  empty?: string;
}

/** The SQL a change will run, highlighted, or the reason it cannot. */
export function SqlPreview({ statements, problem, empty }: Props) {
  if (problem) {
    return (
      <div className="banner error" role="alert">
        {problem}
      </div>
    );
  }
  return (
    <code className="st-code" aria-label="SQL preview">
      {statements.length === 0 ? (
        <span className="dim">{empty ?? ""}</span>
      ) : (
        statements.map((s, i) => (
          <div key={i}>
            {tokenize(s).map((t, j) => (
              <span key={j} className={`tk-${t.kind}`}>
                {t.text}
              </span>
            ))}
          </div>
        ))
      )}
    </code>
  );
}
