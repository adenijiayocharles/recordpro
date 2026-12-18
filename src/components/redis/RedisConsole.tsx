import { useEffect, useRef, useState } from "react";
import { api, errorMessage } from "@/lib/api";
import type { Conn } from "@/lib/types";
import { ConfirmDialog } from "@/components/dialogs/ConfirmDialog";

const MAX_LINES = 200;

interface ConsoleLine {
  cmd: string;
  text: string;
  error: boolean;
}

interface Props {
  conn: Conn;
  db: number;
  /** A command changed data, so the key list and the open key should be read again. */
  onChanged: () => void;
}

/** A redis-cli style prompt: history with the arrow keys, replies printed as redis-cli prints them, and a question before anything destructive. */
export function RedisConsole({ conn, db, onChanged }: Props) {
  const [lines, setLines] = useState<ConsoleLine[]>([]);
  const [input, setInput] = useState("");
  const [recall, setRecall] = useState<number | null>(null);
  const [running, setRunning] = useState(false);
  const [confirmLine, setConfirmLine] = useState<{ line: string; why: string } | null>(null);
  const outputRef = useRef<HTMLDivElement>(null);
  const cliPrompt = `${conn.config.host}:${conn.config.port}${db ? `[${db}]` : ""}>`;

  /** Run a console line; a destructive one asks first. */
  const runLine = async (line: string, confirmed: boolean) => {
    setRunning(true);
    try {
      const r = await api.redisCommand(conn.id, db, line, confirmed);
      if (r.confirm) {
        setConfirmLine({ line, why: r.confirm });
        return;
      }
      setLines((l) => [...l, { cmd: line, text: r.text, error: false }].slice(-MAX_LINES));
      if (r.changed) {
        onChanged();
      }
    } catch (e) {
      setLines((l) => [...l, { cmd: line, text: errorMessage(e), error: true }].slice(-MAX_LINES));
    } finally {
      setRunning(false);
    }
  };

  useEffect(() => {
    outputRef.current?.scrollTo({ top: outputRef.current.scrollHeight });
  }, [lines]);

  const onConsoleKey = (e: React.KeyboardEvent<HTMLInputElement>) => {
    const past = lines.map((l) => l.cmd);
    if (e.key === "ArrowUp" && past.length) {
      e.preventDefault();
      const at = recall === null ? past.length - 1 : Math.max(0, recall - 1);
      setRecall(at);
      setInput(past[at]);
    } else if (e.key === "ArrowDown" && recall !== null) {
      e.preventDefault();
      const at = recall + 1;
      setRecall(at >= past.length ? null : at);
      setInput(at >= past.length ? "" : past[at]);
    }
  };

  const submitLine = (e: React.FormEvent) => {
    e.preventDefault();
    const line = input.trim();
    if (!line || running) return;
    setInput("");
    setRecall(null);
    if (line.toLowerCase() === "clear") {
      setLines([]);
      return;
    }
    void runLine(line, false);
  };

  return (
    <>
    <div className="redis-console" aria-label="Console">
      <span className="redis-console-title">Console</span>
      <div className="redis-output" ref={outputRef} aria-live="polite">
        {lines.map((l, i) => (
          <div key={i}>
            <div className="redis-prompt">
              {cliPrompt} <span className="redis-cmd">{l.cmd}</span>
            </div>
            <pre className={"redis-reply" + (l.error ? " err" : "")}>{l.text}</pre>
          </div>
        ))}
      </div>
      <form className="redis-prompt redis-input-row" onSubmit={submitLine}>
        <label htmlFor="redis-cli">{cliPrompt}</label>
        <input id="redis-cli" type="text" className="redis-input" value={input} spellCheck={false} autoComplete="off" placeholder="Type a command" disabled={running} onChange={(e) => setInput(e.target.value)} onKeyDown={onConsoleKey} />
      </form>
    </div>
    {confirmLine && (
      <ConfirmDialog
        title="Run this command?"
        message={`${confirmLine.line}\n\n${confirmLine.why}. It cannot be undone.`}
        confirmLabel="Run"
        onCancel={() => {
          setLines((l) => [...l, { cmd: confirmLine.line, text: "Cancelled", error: true }]);
          setConfirmLine(null);
        }}
        onConfirm={() => {
          const line = confirmLine.line;
          setConfirmLine(null);
          void runLine(line, true);
        }}
      />
    )}
    </>
  );
}
