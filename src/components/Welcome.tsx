import { Icon, PATHS } from "./Icon";
import { Logo } from "./Header";
import type { Recent } from "../lib/recents";

interface Props {
  recents: Recent[];
  error: string | null;
  busy: boolean;
  onNewSource: () => void;
  onOpenFile: () => void;
  onOpenSample: () => void;
  onOpenRecent: (r: Recent) => void;
  onForget: (path: string) => void;
}

export function Welcome({ recents, error, busy, onNewSource, onOpenFile, onOpenSample, onOpenRecent, onForget }: Props) {
  return (
    <div className="welcome">
      <header className="header">
        <Logo />
        <div className="grow" />
        <button type="button" className="icon-btn" aria-label="Settings" disabled title="Settings is not built yet">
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
            <span className="card-text">SQLite today. PostgreSQL, MySQL and more are on the way.</span>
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
          <h2 id="recent-h">Recent data sources</h2>
          {recents.length === 0 ? (
            <div className="empty">
              <Icon d={PATHS.database} size={32} width={1.5} />
              <span className="empty-title">No data sources yet</span>
              <button type="button" className="link" onClick={onNewSource}>
                Add your first data source
              </button>
            </div>
          ) : (
            <ul className="recent-list">
              {recents.map((r) => (
                <li key={r.path}>
                  <span className="recent-name">{r.name}</span>
                  <span className="recent-path" title={r.path}>
                    {r.path}
                  </span>
                  <button type="button" className="btn small" disabled={busy} onClick={() => onOpenRecent(r)}>
                    Open
                  </button>
                  <button type="button" className="icon-btn small" aria-label={`Remove ${r.name} from the list`} onClick={() => onForget(r.path)}>
                    <Icon d={PATHS.close} size={14} />
                  </button>
                </li>
              ))}
            </ul>
          )}
        </section>
      </main>

      <footer className="statusbar">
        <span>RecordPro 0.1.0</span>
      </footer>
    </div>
  );
}
