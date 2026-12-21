import { useEffect, useMemo, useState } from "react";
import { open } from "@tauri-apps/plugin-dialog";
import { Dialog } from "@/components/dialogs/Dialog";
import { Button } from "@/components/common/ui";
import { api, errorMessage, type ConnectionConfig, type ImportFound } from "@/lib/api";
import { addressOf, defaultSelection, groupFound, importLabel } from "@/lib/app/importConnections";
import { DRIVER_LABEL } from "@/lib/types";

interface Props {
  onClose: () => void;
  /** The new data sources, already saved. */
  onImported: (added: ConnectionConfig[]) => void;
}

export function ImportConnectionsDialog({ onClose, onImported }: Props) {
  const [found, setFound] = useState<ImportFound[] | null>(null);
  const [active, setActive] = useState<string | null>(null);
  const [ticked, setTicked] = useState<Record<string, Set<number>>>({});
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);

  const select = (list: ImportFound[], tool: string | null) => {
    const groups = groupFound(list);
    setTicked(Object.fromEntries(groups.map((g) => [g.tool, defaultSelection(g)])));
    setActive(tool ?? groups.find((g) => g.items.length > 0)?.tool ?? groups[0]?.tool ?? null);
  };

  useEffect(() => {
    let live = true;
    api
      .importScan()
      .then((list) => {
        if (!live) return;
        setFound(list);
        select(list, null);
      })
      .catch((e) => {
        if (!live) return;
        setFound([]);
        setError(errorMessage(e));
      });
    return () => {
      live = false;
    };
  }, []);

  const groups = useMemo(() => groupFound(found ?? []), [found]);
  const group = groups.find((g) => g.tool === active) ?? null;
  const picked = group ? (ticked[group.tool] ?? new Set<number>()) : new Set<number>();

  const choose = async () => {
    setError(null);
    try {
      const path = await open({ multiple: false, directory: false });
      if (typeof path !== "string") return;
      setBusy(true);
      const file = await api.importReadFile(path);
      const list = [...(found ?? []).filter((f) => f.path !== file.path), file];
      setFound(list);
      // Keep what was already ticked; the new file's own rows start ticked.
      const next = groupFound(list);
      setTicked((t) => Object.fromEntries(next.map((g) => [g.tool, g.tool === file.tool ? defaultSelection(g) : (t[g.tool] ?? defaultSelection(g))])));
      setActive(file.tool);
    } catch (e) {
      setError(errorMessage(e));
    } finally {
      setBusy(false);
    }
  };

  const toggle = (i: number) =>
    setTicked((t) => {
      if (!group) return t;
      const next = new Set(t[group.tool]);
      if (!next.delete(i)) next.add(i);
      return { ...t, [group.tool]: next };
    });

  const all = group !== null && group.items.length > 0 && picked.size === group.items.length;
  const toggleAll = () =>
    setTicked((t) => (group ? { ...t, [group.tool]: all ? new Set() : new Set(group.items.map((_, i) => i)) } : t));

  const run = async () => {
    if (!group || picked.size === 0) return;
    setBusy(true);
    setError(null);
    try {
      const added = await api.importConnections(group.items.filter((_, i) => picked.has(i)));
      onImported(added);
      onClose();
    } catch (e) {
      setError(errorMessage(e));
      setBusy(false);
    }
  };

  return (
    <Dialog title="Import connections" onClose={onClose} busy={busy} className="import-conn">
      <div className="import-conn-body">
        <nav className="import-conn-tools" aria-label="Found on this computer">
          <span className="ddl-h">Found on this computer</span>
          {found === null && <span className="dim">Looking…</span>}
          {found !== null && groups.length === 0 && <span className="dim">Nothing found in the usual places.</span>}
          {groups.map((g) => (
            <button key={g.tool} type="button" className={"import-conn-tool" + (g.tool === active ? " on" : "")} aria-current={g.tool === active} onClick={() => setActive(g.tool)}>
              <span>{g.label}</span>
              <span className="dim">{g.items.length}</span>
            </button>
          ))}
          <Button type="button" disabled={busy} onClick={() => void choose()}>
            Choose a file…
          </Button>
        </nav>

        <section className="import-conn-main" aria-label="Connections">
          {group === null ? (
            <p className="dim import-conn-empty">
              Choose a DataGrip <code>dataSources.xml</code>, a DBeaver <code>data-sources.json</code>, a TablePlus <code>Connections.plist</code>, a pgAdmin <code>servers.json</code> or database, or a Beekeeper Studio database.
            </p>
          ) : (
            <>
              {group.errors.map((m) => (
                <div key={m} className="banner error" role="alert">
                  {m}
                </div>
              ))}
              {group.items.length === 0 && group.errors.length === 0 && <p className="dim import-conn-empty">No connections that RecordPro can use.</p>}
              {group.items.length > 0 && (
                <table className="import-conn-table">
                  <thead>
                    <tr>
                      <th>
                        <input type="checkbox" aria-label="Select all" checked={all} onChange={toggleAll} />
                      </th>
                      <th>Name</th>
                      <th>Type</th>
                      <th>Address</th>
                      <th>From</th>
                      <th>Status</th>
                    </tr>
                  </thead>
                  <tbody>
                    {group.items.map((c, i) => (
                      <tr key={i}>
                        <td>
                          <input type="checkbox" aria-label={`Import ${c.name}`} checked={picked.has(i)} onChange={() => toggle(i)} />
                        </td>
                        <td>{c.name}</td>
                        <td>{DRIVER_LABEL[c.driver]}</td>
                        <td className="import-conn-addr" title={addressOf(c)}>
                          {addressOf(c)}
                        </td>
                        <td className="import-conn-addr" title={c.source}>
                          {c.source.split("/").slice(-3).join("/")}
                        </td>
                        <td>
                          <span className={"pill " + (c.existing ? "amber" : "green")}>{c.existing ? "Already added" : "New"}</span>
                        </td>
                      </tr>
                    ))}
                  </tbody>
                </table>
              )}
              {group.skipped > 0 && <p className="dim">{group.skipped} left out: another kind of database, or no address.</p>}
            </>
          )}
          {group?.tool === "datagrip" && (
            <p className="dim import-conn-note">DataGrip data sources live inside project folders, and a project you downloaded can point anywhere. Check each address and tick only the ones you recognise.</p>
          )}
          <p className="dim import-conn-note">Passwords are not imported. Open an imported data source and use Edit to enter one.</p>
          {error && (
            <div className="banner error" role="alert">
              {error}
            </div>
          )}
        </section>
      </div>

      <div className="dialog-foot import-foot">
        <span className="dim">{group ? `${picked.size} of ${group.items.length} selected` : ""}</span>
        <div className="grow" />
        <Button type="button" disabled={busy} onClick={onClose}>
          Cancel
        </Button>
        <Button type="button" variant="primary" disabled={busy || picked.size === 0} onClick={() => void run()}>
          {busy ? "Importing…" : importLabel(picked.size)}
        </Button>
      </div>
    </Dialog>
  );
}
