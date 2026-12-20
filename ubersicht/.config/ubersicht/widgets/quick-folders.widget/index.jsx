import { css, run } from 'uebersicht';

export const refreshFrequency = 60000;

export const command =
  'PATH="/opt/homebrew/bin:/usr/local/bin:/usr/bin:/bin:$HOME/.local/bin:$PATH" /usr/bin/env python3 "$HOME/Scripts/widgets/fetch_folders.py"';

const ACTION = '"$HOME/Scripts/widgets/actions.sh"';

const execAction = (args) => {
  run(`PATH="/opt/homebrew/bin:/usr/local/bin:/usr/bin:/bin:$HOME/.local/bin:$PATH" ${ACTION} ${args}`);
};

const sq = (s) => `'${String(s || '').replace(/'/g, "'\\''")}'`;

export const className = css`
  top: 46px;
  right: 28px;
  width: 230px;
  font-family: -apple-system, BlinkMacSystemFont, "SF Pro Text", "SF Pro Display", system-ui, sans-serif;
  font-size: 12px;
  line-height: 1.35;
  color: #282930;
  z-index: 2;
  user-select: none;
  -webkit-font-smoothing: antialiased;
  box-sizing: border-box;

  * {
    box-sizing: border-box;
  }

  .card {
    border-radius: 16px;
    padding: 14px 15px;
    backdrop-filter: blur(28px) saturate(145%);
    -webkit-backdrop-filter: blur(28px) saturate(145%);
    border: 1px solid rgba(40, 41, 48, 0.11);
    box-shadow: 0 12px 32px rgba(37, 38, 45, 0.1), inset 0 1px 0 rgba(255, 255, 255, 0.78);
    transition: border-color 180ms ease;
  }

  .card:hover {
    border-color: rgba(40, 41, 48, 0.18);
  }

  .header {
    display: flex;
    align-items: center;
    justify-content: space-between;
    margin-bottom: 8px;
  }

  .title {
    font-size: 12.5px;
    font-weight: 600;
    letter-spacing: -0.015em;
  }

  .reveal {
    opacity: 0;
    transition: opacity 150ms ease;
  }

  .card:hover .reveal {
    opacity: 1;
  }

  .ghost-icon {
    background: transparent;
    border: none;
    border-radius: 6px;
    color: inherit;
    font-family: inherit;
    font-size: 11px;
    padding: 2px 5px;
    cursor: pointer;
    opacity: 0.65;
    line-height: 1.2;
    transition: background 130ms ease, opacity 130ms ease;
  }

  .ghost-icon:hover {
    background: rgba(40, 41, 48, 0.09);
    opacity: 1;
  }

  .row {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 8px;
    padding: 7px 6px;
    margin: 0 -6px;
    border-radius: 9px;
    border-bottom: 1px solid rgba(40, 41, 48, 0.06);
    cursor: pointer;
    transition: background 130ms ease;
  }

  .row:last-child {
    border-bottom: none;
    padding-bottom: 3px;
  }

  .row:hover {
    background: rgba(40, 41, 48, 0.06);
  }

  .row-left {
    display: flex;
    align-items: center;
    gap: 9px;
    min-width: 0;
    flex: 1;
  }

  .folder-icon {
    width: 15px;
    height: 15px;
    flex-shrink: 0;
    opacity: 0.72;
  }

  .folder-meta {
    min-width: 0;
    display: flex;
    flex-direction: column;
  }

  .folder-name {
    font-size: 12px;
    font-weight: 500;
    white-space: nowrap;
    overflow: hidden;
    text-overflow: ellipsis;
  }

  .folder-parent {
    font-size: 10px;
    opacity: 0.5;
    white-space: nowrap;
    overflow: hidden;
    text-overflow: ellipsis;
  }

  .term-btn {
    background: transparent;
    border: none;
    border-radius: 6px;
    color: inherit;
    font-family: "JetBrainsMono Nerd Font", ui-monospace, Menlo, monospace;
    font-size: 9.5px;
    font-weight: 600;
    padding: 3px 5px;
    cursor: pointer;
    opacity: 0;
    flex-shrink: 0;
    transition: opacity 130ms ease, background 130ms ease;
  }

  .row:hover .term-btn {
    opacity: 0.68;
  }

  .term-btn:hover {
    opacity: 1 !important;
    background: rgba(40, 41, 48, 0.1);
  }

  .muted {
    font-size: 11px;
    opacity: 0.56;
  }
`;

function hexToRgba(hex, alpha) {
  const clean = (hex || '#edeef2').replace('#', '');
  if (clean.length !== 6) return `rgba(237, 238, 242, ${alpha})`;
  const r = parseInt(clean.slice(0, 2), 16);
  const g = parseInt(clean.slice(2, 4), 16);
  const b = parseInt(clean.slice(4, 6), 16);
  return `rgba(${r}, ${g}, ${b}, ${alpha})`;
}

const FolderIcon = () => (
  <svg
    className="folder-icon"
    viewBox="0 0 16 16"
    fill="none"
    stroke="currentColor"
    strokeWidth="1.4"
    strokeLinecap="round"
    strokeLinejoin="round"
  >
    <path d="M1.75 4.25A1.5 1.5 0 0 1 3.25 2.75h2.9l1.35 1.5h5.25a1.5 1.5 0 0 1 1.5 1.5v5.75a1.5 1.5 0 0 1-1.5 1.5h-9.5a1.5 1.5 0 0 1-1.5-1.5v-7.25Z" />
  </svg>
);

export const render = ({ output, error }) => {
  if (error) {
    return (
      <div className="card" style={{ background: 'rgba(237,238,242,0.72)' }}>
        <div className="title">Carpetas</div>
        <div className="muted" style={{ marginTop: 4 }}>{String(error).slice(0, 80)}</div>
      </div>
    );
  }

  let data = null;
  try {
    data = JSON.parse(output || '{}');
  } catch (e) {
    return (
      <div className="card" style={{ background: 'rgba(237,238,242,0.72)' }}>
        <div className="title">Carpetas</div>
        <div className="muted" style={{ marginTop: 4 }}>Cargando…</div>
      </div>
    );
  }

  const theme = data.theme || {};
  const cardStyle = {
    background: hexToRgba(theme.background || '#edeef2', 0.72),
    color: theme.foreground || '#282930',
  };
  const folders = data.folders || [];

  return (
    <div className="card" style={cardStyle}>
      <div className="header">
        <span className="title">Carpetas</span>
        <button
          className="ghost-icon reveal"
          title="Actualizar carpetas"
          onClick={() => execAction('force-refresh folders')}
        >
          ↻
        </button>
      </div>

      {folders.length > 0 ? (
        <div>
          {folders.slice(0, 5).map((f, idx) => (
            <div
              key={idx}
              className="row"
              title={`${f.path} — clic para Finder`}
              onClick={() => execAction(`open-folder ${sq(f.path)}`)}
            >
              <div className="row-left">
                <FolderIcon />
                <div className="folder-meta">
                  <span className="folder-name">{f.name}</span>
                  <span className="folder-parent">{f.parent}</span>
                </div>
              </div>
              <button
                className="term-btn"
                title="Abrir en Kitty"
                onClick={(e) => {
                  e.stopPropagation();
                  execAction(`open-folder-kitty ${sq(f.path)}`);
                }}
              >
                &gt;_
              </button>
            </div>
          ))}
        </div>
      ) : (
        <div className="muted">Sin carpetas recientes</div>
      )}
    </div>
  );
};
