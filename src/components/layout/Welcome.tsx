import { useEffect, useState } from "react";
import { appVersion } from "@/lib/app/updater";
import { Icon, PATHS } from "@/components/common/Icon";
import { Logo } from "@/components/layout/Header";
import { WelcomeArt } from "@/components/layout/WelcomeArt";
import type { ConnectionConfig } from "@/lib/api";
import { DRIVER_LABEL, connDetail } from "@/lib/types";

interface Props {
  saved: ConnectionConfig[];
  error: string | null;
  busy: boolean;
  onNewSource: () => void;
  onOpenFile: () => void;
  onOpenSample: () => void;
  onOpenSaved: (c: ConnectionConfig) => void;
  onRemove: (c: ConnectionConfig) => void;
  onEdit: (c: ConnectionConfig) => void;
  onImportConnections: () => void;
  onSettings: () => void;
}

export function Welcome({ saved, error, busy, onNewSource, onOpenFile, onOpenSample, onOpenSaved, onRemove, onEdit, onImportConnections, onSettings }: Props) {
  const [version, setVersion] = useState("");
  useEffect(() => {
    appVersion().then(setVersion, () => setVersion(""));
  }, []);
  return (
    <div className="welcome">
      <header className="header">
        <Logo />
        <div className="grow" />
        <button type="button" className="icon-btn" aria-label="Settings" title="Settings (⌘,)" onClick={onSettings}>
          <Icon d={PATHS.gear} size={18} />
        </button>
      </header>

      <main className="welcome-main">
        <div className="welcome-intro">
          <h1>Welcome to RecordPro</h1>
          <p>Connect a database to browse tables, write queries and edit data.</p>
        </div>

        {error && (
          <div className="banner error" role="alert">
            {error}
          </div>
        )}

        <div className="cards">
          <button type="button" className="card primary" onClick={onNewSource} disabled={busy}>
            <span className="card-icon">
              <Icon d={PATHS.database} size={20} />
            </span>
            <span className="card-title">New data source</span>
            <span className="card-text">PostgreSQL, MySQL, SQLite or MongoDB, with SSH tunnel and SSL.</span>
          </button>
          <button type="button" className="card" onClick={onOpenFile} disabled={busy}>
            <span className="card-icon">
              <Icon d={PATHS.file} size={20} />
            </span>
            <span className="card-title">Open SQLite file</span>
            <span className="card-text">Pick a .sqlite, .sqlite3 or .db file.</span>
          </button>
          <button type="button" className="card" onClick={onOpenSample} disabled={busy}>
            <span className="card-icon">
              <Icon d={PATHS.layers} size={20} />
            </span>
            <span className="card-title">Try the sample database</span>
            <span className="card-text">A small shop with customers, orders and payments.</span>
          </button>
        </div>

        <section aria-labelledby="recent-h" className="recent">
          <h2 id="recent-h">
            Data sources
            <button type="button" className="link" onClick={onImportConnections}>
              Import from another tool
            </button>
          </h2>
          {saved.length === 0 ? (
            <div className="empty">
              <Icon d={PATHS.database} size={32} width={1.5} />
              <span className="empty-title">No data sources yet</span>
              <button type="button" className="link" onClick={onNewSource}>
                Add your first data source
              </button>
            </div>
          ) : (
            <ul className="recent-list">
              {saved.map((c) => (
                <li key={c.id}>
                  <span className="recent-name">{c.name}</span>
                  <span className="recent-path" title={connDetail(c)}>
                    {DRIVER_LABEL[c.driver]} · {c.driver === "sqlite" ? (c.file ?? "") : connDetail(c)}
                  </span>
                  <button type="button" className="icon-btn small" disabled={busy} aria-label={`Open ${c.name}`} title="Open" onClick={() => onOpenSaved(c)}>
                    <Icon d={PATHS.play} size={14} />
                  </button>
                  <button type="button" className="icon-btn small" disabled={busy} aria-label={`Edit ${c.name}`} title="Edit" onClick={() => onEdit(c)}>
                    <Icon d={PATHS.edit} size={14} />
                  </button>
                  <button type="button" className="icon-btn small" aria-label={`Remove ${c.name}`} title="Remove" onClick={() => onRemove(c)}>
                    <Icon d={PATHS.close} size={14} />
                  </button>
                </li>
              ))}
            </ul>
          )}
        </section>

        <WelcomeArt />
      </main>

      <footer className="statusbar">
        <span>RecordPro{version ? ` ${version}` : ""}</span>
      </footer>
    </div>
  );
}
