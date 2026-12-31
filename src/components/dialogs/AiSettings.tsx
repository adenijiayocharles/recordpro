import { useEffect, useState } from "react";
import { Button } from "@/components/common/ui";
import { api, errorMessage } from "@/lib/api";
import { copyText } from "@/lib/app/clipboard";
import { useAiActivity } from "@/lib/hooks/useAiActivity";
import { useFlash } from "@/lib/hooks/useFlash";

/** How to connect an assistant, what that means, and the switch that stops them all. */
export function AiSettings() {
  const [path, setPath] = useState<string | null>(null);
  const [problem, setProblem] = useState<string | null>(null);
  const [said, flash] = useFlash<string>(2000);
  const { stopped } = useAiActivity();
  useEffect(() => {
    api.aiCommand().then(setPath, (e) => setProblem(errorMessage(e)));
  }, []);
  const command = path === null ? "" : `claude mcp add recordpro -- ${/^[\w./-]+$/.test(path) ? path : `"${path}"`} --mcp`;
  const json = path === null ? "" : JSON.stringify({ mcpServers: { recordpro: { command: path, args: ["--mcp"] } } }, null, 2);
  const copy = (what: string, text: string) => void copyText(text).then((ok) => flash(ok ? `${what} copied` : "Could not copy. Select the text instead."));
  return (
    <>
      <h2>AI access</h2>
      <p className="set-foot">
        An AI assistant can read your schema and run read-only queries through RecordPro. Nothing is shared until you set a data source’s AI access to Ask or Allow and save it (PostgreSQL, MySQL and SQLite).
      </p>
      {problem !== null ? (
        <p role="alert" className="set-foot">
          {problem}
        </p>
      ) : (
        <>
          <h3>Claude Code</h3>
          <pre className="ai-sql">{command}</pre>
          <Button disabled={path === null} onClick={() => copy("Command", command)}>
            Copy command
          </Button>
          <h3>Other assistants (MCP configuration)</h3>
          <pre className="ai-sql">{json}</pre>
          <Button disabled={path === null} onClick={() => copy("JSON", json)}>
            Copy JSON
          </Button>
        </>
      )}
      <p role="status" className="set-foot">
        {said}
      </p>
      <h3>Before you turn it on</h3>
      <ul className="ai-risks">
        <li>Rows the assistant reads go to its AI provider.</li>
        <li>Text stored in a database can try to steer the assistant.</li>
        <li>With Allow, any program running as you could query that source through RecordPro without its password. Ask does not have this problem.</li>
      </ul>
      <p className="set-foot">The strongest protection is a database user that can only read. Use one for any source an assistant can reach.</p>
      <Button onClick={() => void api.aiStop(!stopped).catch((e) => flash(errorMessage(e)))}>{stopped ? "Turn AI access back on" : "Stop all AI access"}</Button>
    </>
  );
}
