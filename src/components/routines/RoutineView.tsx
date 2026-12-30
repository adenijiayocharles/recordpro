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
  onUnsaved: (dirty: boolean) => void;
  onSaved: (kind: RoutineKind, name: string) => void;
  onDrop: (kind: RoutineKind, name: string) => void;
  onRefresh: () => void;
}

/** One function or procedure: its code, and saving, running and dropping it. */
export function RoutineView(props: Props) {
  const { conn, schema, routineKind, name } = props;
  const [reload, setReload] = useState(0);
  /** The last request to run that was acted on. Kept here, so that a reload cannot act on it again. */
  const ranFor = useRef<number | undefined>(undefined);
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
  return <Routine key={reload} {...props} detail={data} takeRun={takeRun} onReload={() => setReload((n) => n + 1)} />;
}

function Routine({ conn, schema, routineKind, name, run, detail, onUnsaved, onSaved, onDrop, onRefresh, onReload, takeRun }: Props & { detail: RoutineDetail | null; onReload: () => void; takeRun: () => boolean }) {
  const [initial] = useState(() => (name === null ? routineTemplate(routineKind) : (detail?.definition ?? "")));
  const [text, setText] = useState(initial);
  const [plan, setPlan] = useState<RoutineSavePlan | null>(null);
  const [outcome, setOutcome] = useState<RoutineSaveOutcome | null>(null);
  const [failure, setFailure] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);
  /** A save dropped the routine and could not put it back, so the next one creates it. */
  const [gone, setGone] = useState(false);

  const hidden = name !== null && detail?.definition == null;
  // The editor gives back `\n` however the server wrote its line breaks.
  const dirty = text.replace(/\r\n/g, "\n") !== initial.replace(/\r\n/g, "\n");
  useEffect(() => {
    onUnsaved(dirty);
    // Only a change of state is worth telling.
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [dirty]);

  const locked = conn.config.advanced.read_only ? "This data source is read-only" : isSystemSchema(conn.config.driver, schema) ? SYSTEM_SCHEMA_HINT : null;
  const original = gone ? null : detail;
  const canSave = !locked && !hidden && !busy && (name === null || dirty || gone);

  const [asking, setAsking] = useState(false);
  const [ran, setRan] = useState<Running | null>(null);
  /** The connection the latest run has to itself, which Stop names. */
  const console_ = useRef("");
  const runs = useRef(0);
  const taken = detail?.parameters.filter((p) => p.mode !== "out") ?? [];
  const canRun = !locked && name !== null && !gone && ran?.kind !== "running";

  const execute = async (args: (string | null)[]) => {
    if (name === null) return;
    setAsking(false);
    setFailure(null);
    const at = ++runs.current;
    console_.current = `routine:${schema}/${routineKind}/${name}/${Date.now()}-${at}`;
    setRan({ kind: "running" });
    try {
      const result = await api.runRoutine(conn.id, schema, name, routineKind, args, console_.current);
      setRan({ kind: "done", run: result, at });
    } catch (e) {
      setRan(null);
      setFailure(errorMessage(e));
    }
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
      setOutcome(result);
      setPlan(null);
      if (result.outcome === "lost") setGone(true);
      onRefresh();
      if (result.outcome === "saved") {
        onUnsaved(false);
        onSaved(result.kind, result.name);
        if (name !== null && result.warnings.length === 0) onReload();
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
        </div>
      )}
      {outcome?.outcome === "lost" && (
        <div className="banner error" role="alert">
          {name} was dropped and could not be created again. {outcome.error}
          <Button onClick={() => void copyText(outcome.definition)}>Copy the old code</Button>
        </div>
      )}
      {outcome?.outcome === "saved" && outcome.warnings.length > 0 && (
        <div className="banner warn" role="alert">
          Saved, but some permissions could not be granted again: {outcome.warnings.join("; ")}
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
          <RoutineResults state={ran} onStop={() => void api.cancelQuery(conn.id, console_.current).catch((e) => setFailure(errorMessage(e)))} />
        </div>
      )}
      {asking && name !== null && <RunRoutineDialog name={name} parameters={taken} onRun={(args) => void execute(args)} onClose={() => setAsking(false)} />}
      {plan && <SaveRoutineDialog plan={plan} busy={busy} onSave={(accept) => void save(accept)} onClose={() => setPlan(null)} />}
    </div>
  );
}
