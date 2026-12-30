import { useEffect, useRef, useState } from "react";
import { Button } from "@/components/common/ui";
import { SqlEditor } from "@/components/console/SqlEditor";
import { RoutineResults, type Running } from "@/components/routines/RoutineResults";
import { RunRoutineDialog } from "@/components/routines/RunRoutineDialog";
import { SaveRoutineDialog } from "@/components/routines/SaveRoutineDialog";
import { api, errorMessage, type RoutineDetail, type RoutineKind, type RoutineSaveOutcome, type RoutineSavePlan } from "@/lib/api";
import { copyText } from "@/lib/app/clipboard";
import { routineTemplate } from "@/lib/db/routines";
import { SYSTEM_SCHEMA_HINT, isSystemSchema } from "@/lib/db/systemSchemas";
import { useLoad } from "@/lib/hooks/useLoad";
import type { Conn } from "@/lib/types";

interface Props {
  conn: Conn;
  schema: string;
  routineKind: RoutineKind;
  /** Null for a routine that does not exist yet. */
  name: string | null;
  active: boolean;
  /** Changes each time the tab is asked to run, which opens the form. */
  run?: number;
  /** How to stop the run in progress, and null once it has ended. */
  onRunning?: (stop: (() => Promise<unknown>) | null) => void;
  onUnsaved: (dirty: boolean) => void;
  onSaved: (kind: RoutineKind, name: string) => void;
  onDrop: (kind: RoutineKind, name: string) => void;
  onRefresh: () => void;
}

type Lost = Extract<RoutineSaveOutcome, { outcome: "lost" }>;

interface Saves {
  outcome: RoutineSaveOutcome | null;
  setOutcome: (outcome: RoutineSaveOutcome | null) => void;
  lost: Lost | null;
  setLost: (lost: Lost | null) => void;
}

/** One function or procedure: its code, and saving, running and dropping it. */
export function RoutineView(props: Props) {
  const { conn, schema, routineKind, name } = props;
  const [reload, setReload] = useState(0);
  /** The last request to run that was acted on. Kept here, so that a reload cannot act on it again. */
  const ranFor = useRef<number | undefined>(undefined);
  /** What the last save had to say, and the old code after one that lost it. Both outlast a reload. */
  const [outcome, setOutcome] = useState<RoutineSaveOutcome | null>(null);
  const [lost, setLost] = useState<Lost | null>(null);
  const { data, error, loading } = useLoad(async () => (name === null ? null : api.routineDetail(conn.id, schema, name, routineKind)), `${conn.id}|${schema}|${routineKind}|${name}|${reload}`);

  if (error) {
    return (
      <div className="grid-message error" role="alert">
        <strong>Could not read {name}</strong>
        <span>{error}</span>
        <Button onClick={() => setReload((n) => n + 1)}>Try again</Button>
      </div>
    );
  }
  if (name !== null && (loading || !data)) return <p className="results-empty">Reading {name}…</p>;
  const takeRun = () => {
    const fresh = props.run !== ranFor.current;
    ranFor.current = props.run;
    return fresh;
  };
  const saves = { outcome, setOutcome, lost, setLost };
  return <Routine key={reload} {...props} {...saves} detail={data} takeRun={takeRun} onReload={() => setReload((n) => n + 1)} />;
}

function Routine({ conn, schema, routineKind, name, run, detail, onUnsaved, onSaved, onDrop, onRefresh, onReload, takeRun, onRunning, outcome, setOutcome, lost, setLost }: Props & Saves & { detail: RoutineDetail | null; onReload: () => void; takeRun: () => boolean }) {
  const [initial] = useState(() => (name === null ? routineTemplate(routineKind) : (detail?.definition ?? "")));
  const [text, setText] = useState(initial);
  const [plan, setPlan] = useState<RoutineSavePlan | null>(null);
  const [failure, setFailure] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);
  /** A save dropped the routine and could not put it back, so the next one creates it. */
  const gone = lost !== null;

  const hidden = name !== null && detail?.definition == null;
  // The editor gives back `\n` however the server wrote its line breaks.
  const dirty = text.replace(/\r\n/g, "\n") !== initial.replace(/\r\n/g, "\n");
  useEffect(() => {
    // Closing the tab would also lose the only copy of a lost routine.
    onUnsaved(dirty || gone);
    // Only a change of state is worth telling.
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [dirty, gone]);

  const locked = conn.config.advanced.read_only ? "This data source is read-only" : isSystemSchema(conn.config.driver, schema) ? SYSTEM_SCHEMA_HINT : null;
  const original = gone && detail ? { ...detail, gone: true } : detail;
  const canSave = !locked && !hidden && !busy && (name === null || dirty || gone);

  const [asking, setAsking] = useState(false);
  const [ran, setRan] = useState<Running | null>(null);
  /** The connection the latest run has to itself, which Stop names. */
  const console_ = useRef("");
  const runs = useRef(0);
  const stopped = useRef(false);
  const taken = detail?.parameters.filter((p) => p.mode !== "out") ?? [];
  const canRun = !locked && name !== null && !gone && ran?.kind !== "running";

  const execute = async (args: (string | null)[]) => {
    if (name === null) return;
    setAsking(false);
    setFailure(null);
    const at = ++runs.current;
    console_.current = `routine:${schema}/${routineKind}/${name}/${Date.now()}-${at}`;
    setRan({ kind: "running" });
    stopped.current = false;
    const session = console_.current;
    onRunning?.(() => api.stopRoutine(conn.id, session));
    try {
      const result = await api.runRoutine(conn.id, schema, name, routineKind, args, console_.current);
      // What the server says of a closed connection says nothing to the person who closed it.
      const error = result.error && stopped.current ? { ...result.error, message: "The routine was stopped", code: null } : result.error;
      setRan({ kind: "done", run: { ...result, error }, at });
    } catch (e) {
      setRan(null);
      setFailure(errorMessage(e));
    } finally {
      onRunning?.(null);
    }
  };
  const stop = () => {
    stopped.current = true;
    void api.stopRoutine(conn.id, console_.current).catch((e) => setFailure(`Could not stop it: ${errorMessage(e)}`));
  };
  const start = () => (taken.length ? setAsking(true) : void execute([]));

  // Asked to run by the Explorer, on opening or again later.
  useEffect(() => {
    if (run && takeRun() && canRun) start();
    // Only a new request starts anything.
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [run]);

  const review = async () => {
    setBusy(true);
    setFailure(null);
    setOutcome(null);
    try {
      setPlan(await api.previewRoutineSave(conn.id, schema, text, original));
    } catch (e) {
      setFailure(errorMessage(e));
    } finally {
      setBusy(false);
    }
  };

  const save = async (acceptGrantLoss: boolean) => {
    setBusy(true);
    try {
      const result = await api.saveRoutine(conn.id, schema, text, original, acceptGrantLoss);
      setPlan(null);
      if (result.outcome === "lost") setLost(result);
      else if (result.outcome === "saved" && lost?.grants.length) {
        setOutcome({ ...result, warnings: [...result.warnings, ...lost.grants.map((g) => `grant again: ${g}`)] });
        setLost(null);
      } else {
        setOutcome(result);
        if (result.outcome === "saved") setLost(null);
      }
      onRefresh();
      if (result.outcome === "saved") {
        onUnsaved(false);
        onSaved(result.kind, result.name);
        if (name !== null) onReload();
      }
    } catch (e) {
      setPlan(null);
      setFailure(errorMessage(e));
    } finally {
      setBusy(false);
    }
  };

  return (
    <div className="routine">
      <div className="toolbar">
        <Button variant="primary" disabled={!canSave} title={locked ?? undefined} onClick={() => void review()}>
          Save
        </Button>
        <Button disabled={!canRun} title={locked ?? (dirty ? "Runs the saved version" : undefined)} onClick={start}>
          Run
        </Button>
        <span className="toolbar-gap" />
        <Button variant="danger" disabled={!!locked || name === null || gone} title={locked ?? undefined} onClick={() => name !== null && onDrop(routineKind, name)}>
          Drop
        </Button>
      </div>
      {hidden && (
        <div className="banner warn" role="status">
          The server does not let this user see the code of {name}, so it cannot be edited here.
        </div>
      )}
      {failure && (
        <div className="banner error" role="alert">
          {failure}
        </div>
      )}
      {outcome?.outcome === "restored" && (
        <div className="banner error" role="alert">
          The new code failed, so the old version was put back. {outcome.error}
          {outcome.warnings.length > 0 && ` Some permissions could not be granted again: ${outcome.warnings.join("; ")}`}
        </div>
      )}
      {lost && (
        <div className="banner error" role="alert">
          {name} is not as it was, and may be gone. {lost.error}
          {lost.grants.length > 0 && ` It had these permissions: ${lost.grants.join("; ")}`}
          <Button onClick={() => void copyText(lost.definition)}>Copy the old code</Button>
        </div>
      )}
      {outcome?.outcome === "saved" && outcome.warnings.length > 0 && (
        <div className="banner warn" role="alert">
          Saved. Permissions to put right: {outcome.warnings.join("; ")}
        </div>
      )}
      <div className="routine-editor">
        <SqlEditor
          initialDoc={initial}
          driver={conn.config.driver}
          schema={conn.schema}
          error={null}
          onChange={setText}
          // The console's check splits at `;`, which would mark every routine body.
          onCheck={async (statements) => statements.map(() => null)}
          onRun={() => undefined}
          plain
          readOnly={!!locked || hidden}
        />
      </div>
      {ran && (
        <div className="routine-results">
          <RoutineResults state={ran} onStop={stop} />
        </div>
      )}
      {asking && name !== null && <RunRoutineDialog name={name} parameters={taken} onRun={(args) => void execute(args)} onClose={() => setAsking(false)} />}
      {plan && <SaveRoutineDialog plan={plan} busy={busy} onSave={(accept) => void save(accept)} onClose={() => setPlan(null)} />}
    </div>
  );
}
