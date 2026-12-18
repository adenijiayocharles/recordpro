/** One line of what ran: when, whether it worked, and what it said. */
export interface LogLine {
  time: string;
  text: string;
  ok: boolean;
}

/** The Output tab: a running log of statements and their outcomes, newest last. */
export function OutputLog({ log }: { log: LogLine[] }) {
  return (
    <div className="output-log" role="log" aria-label="Output">
      {log.length === 0 ? (
        <p className="results-empty">Nothing has run yet.</p>
      ) : (
        log.map((l, i) => (
          <div key={i} className={"log-line" + (l.ok ? "" : " bad")}>
            <span className="log-time">[{l.time}]</span>
            {!l.ok && <span className="log-pill">error</span>}
            <span>{l.text}</span>
          </div>
        ))
      )}
    </div>
  );
}
